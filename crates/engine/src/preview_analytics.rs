//! The estimates of a chart's analytics in `visual.data`: a line chart's anomalies
//! (`data.anomalies`) and forecasts (`data.forecast`) and the values of its average, minimum,
//! maximum, median, percentile, trend and ratio lines (`data.lines`), made from every row of the
//! result, and the limits of what is shown (`data.analytics_limits`). The arithmetic is
//! `bicraft_render`'s (`anomaly`, `forecast`, `lines`); the anomalies and forecasts are BIcraft's
//! own estimates, not Power BI's (docs/formats/pbir.md "Chart specifics").
//!
//! Role: evaluate visual statistics

use bicraft_render::forecast::{self, Forecast, Refusal};
use bicraft_render::limits::Limit;
use bicraft_render::lines::{self, Asked, Cell};

use super::columns::ColumnRows;
use super::*;
use crate::visual_extras::{AnomalySpec, ForecastSpec};

/// Most legend series forecast (the renderer's own bound).
const MAX_SERIES: usize = 12;

/// A visual's sorted rows: evaluated one by one, or kept as columns (no estimate is asked then).
#[derive(Clone, Copy)]
pub(super) enum Sorted<'a> {
    Rows(&'a [Vec<Out>]),
    Columns(&'a ColumnRows),
}

/// Adds the estimates, the lines' values and the limits to `o`, the data of `v`: `columns` and
/// `rows` its sorted result, `whole` when they are all its rows, `cap` how many of them the data
/// gives, `bars` the error bars asked and evaluated.
pub(super) fn add(
    o: &mut Map<String, Value>,
    v: &Visual,
    (model, ends): (&SemanticModel, &[(&'static str, f64)]),
    (columns, sorted): (&[Value], Sorted<'_>),
    whole: bool,
    cap: usize,
    bars: (usize, usize),
) {
    let mut limits = crate::visual_extras::spec_limits(v, Some(model));
    let rows = match sorted {
        Sorted::Rows(rows) => rows,
        Sorted::Columns(_) => &[],
    };
    let mut say = |code: &str| limits.extend(Limit::of(code));
    if bars.1 < bars.0 {
        say("error_bounds");
    }
    let blocked = |limits: &[Limit], kind: &str| limits.iter().any(|l| l.kind == kind && !l.drawn);
    if let Some(spec) = crate::visual_extras::anomaly_detection(v).filter(|_| !rows.is_empty())
        && !blocked(&limits, "anomaly_detection")
    {
        match anomalies(rows, cap, &spec) {
            Ok(a) => {
                o.insert("anomalies".into(), a);
                if !whole {
                    limits.extend(Limit::of("anomaly_rows"));
                }
            }
            Err(code) => limits.extend(Limit::of(code)),
        }
    }
    if let Some(spec) = crate::visual_extras::forecast_spec(v).filter(|_| !rows.is_empty())
        && !blocked(&limits, "forecast")
    {
        if whole {
            let (f, codes) = forecasts(rows, v, &spec);
            if let Some(f) = f {
                o.insert("forecast".into(), f);
            }
            limits.extend(codes.into_iter().filter_map(Limit::of));
        } else {
            limits.extend(Limit::of("forecast_rows"));
        }
    }
    if whole && let Some(asked) = asked(v, Some(model), ends) {
        let leave = shown_as(v);
        let l = match sorted {
            Sorted::Rows(rows) => lines::of_rows(&asked, columns, &leave, &Evaluated(rows)),
            Sorted::Columns(c) => lines::of_rows(&asked, columns, &leave, c),
        };
        if let Some(l) = l {
            limits.extend(cut(&asked, columns.len(), &l));
            o.insert(LINES.into(), l);
        }
    }
    put_limits(o, limits);
}

/// Adds `limits` to those the data `o` gives.
fn put_limits(o: &mut Map<String, Value>, limits: Vec<Limit>) {
    if limits.is_empty() {
        return;
    }
    let list = o
        .entry("analytics_limits")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(a) = list.as_array_mut() {
        a.extend(limits.into_iter().map(Limit::json));
    }
}

// --- analysis lines ----------------------------------------------------------------------------

/// The key of the lines' values in `visual.data`.
pub(super) const LINES: &str = "lines";

/// What says that the lines `l` are not all there: those left out follow the points drawn.
fn cut(asked: &Asked, columns: usize, l: &Value) -> Vec<Limit> {
    if !lines::is_cut(l) {
        return Vec::new();
    }
    let every: Vec<usize> = (0..columns).collect();
    let kinds = asked.kinds_of(&every);
    kinds.into_iter().filter_map(Limit::of_rows).collect()
}

/// Whether `v` has analysis lines that read its values.
fn has_lines(v: &Visual) -> bool {
    let objects = v.visual_extra.get("objects");
    objects.is_some_and(|o| {
        ["referenceLine", "trend", "ratioLine"]
            .iter()
            .any(|k| o.get(k).is_some())
    })
}

/// The ends of the X axis of `v` that a measure gives, under the visual's outer `filters`, for a visual with
/// lines: the renderer leaves out the points past them ([`crate::bound_values`]).
pub(super) fn ends(ctx: &mut Ctx<'_>, v: &Visual, filters: &[Item]) -> Vec<(&'static str, f64)> {
    if !has_lines(v) {
        return Vec::new();
    }
    let bound = crate::bound_values::x_ends(v);
    if bound.is_empty() {
        return Vec::new();
    }
    let fields: Vec<FieldRef> = bound.iter().map(|(_, f)| f.clone()).collect();
    // (an end that cannot be computed is not on the axis either)
    let Ok(values) = general::values_in(ctx, &fields, filters) else {
        return Vec::new();
    };
    let end = |((key, _), x): ((&'static str, FieldRef), Out)| {
        Some((key, out_json(&x).as_f64().filter(|x| x.is_finite())?))
    };
    bound.into_iter().zip(values).filter_map(end).collect()
}

/// The lines of `v` that read its values, as its format gives them to the renderer; `None`
/// without any. `ends`: those of its axis that a measure gives ([`ends`]).
pub(super) fn asked(
    v: &Visual,
    model: Option<&SemanticModel>,
    ends: &[(&'static str, f64)],
) -> Option<Asked> {
    if !has_lines(v) {
        return None;
    }
    let props = crate::visual_props::extract_props(v);
    let mut format = crate::theme::visual_format(v, None);
    if !format.is_object() {
        format = json!({});
    }
    if let Some(f) = format.as_object_mut() {
        let l = crate::snapshot::reference_lines(v, &props, model);
        f.insert("reference_lines".into(), Value::Array(l));
        if let Some(sm) = crate::snapshot::small_multiples(v, &props, model) {
            f.insert("small_multiples".into(), sm);
        }
        for (key, x) in ends {
            let axis = f.entry("x_axis").or_insert_with(|| json!({}));
            if let Some(axis) = axis.as_object_mut() {
                axis.insert((*key).into(), json!(x));
            }
        }
    }
    Asked::of(&format)
}

/// The fields of `v` shown as a percentage of a total: their values change after the evaluation.
fn shown_as(v: &Visual) -> Vec<usize> {
    (0..v.fields.len())
        .filter(|i| v.fields.get(*i).is_some_and(|b| b.show_as.is_some()))
        .collect()
}

/// A stored value as the lines tell it apart: as its JSON does ([`cell_json`]).
pub(super) fn line_cell(c: &CellValue) -> Cell<'_> {
    match c {
        CellValue::Text(t) => Cell::Text(t),
        c => line_plain(c),
    }
}

/// [`line_cell`] of the value of `code`, a text borrowed where it was read or from the values written out.
pub(super) fn line_text(values: &super::store::Values, code: usize) -> Cell<'_> {
    match values.text_in_place(code) {
        Some(t) => Cell::Text(t),
        None if values.in_place() => Cell::Blank,
        None => values.get(code).map_or(Cell::Blank, line_cell),
    }
}

/// [`line_cell`] of any value but a text.
pub(super) fn line_plain(c: &CellValue) -> Cell<'static> {
    match c {
        CellValue::Null | CellValue::Text(_) => Cell::Blank,
        CellValue::Int(n) => Cell::Num(*n as f64),
        CellValue::Real(x) => Cell::Num(*x),
        CellValue::Decimal(n) => Cell::Num(*n as f64 / 10_000.0),
        CellValue::Bool(b) => Cell::Bool(*b),
        // the milliseconds rounded, then the second written (`ole_to_iso`)
        CellValue::DateTime(x) if x.is_finite() && x.abs() <= 3_000_000.0 => {
            let days = x.floor();
            let ms = ((x - days) * 86_400_000.0).round();
            Cell::Date((days * 86_400.0 + (ms / 1000.0).floor()) as i64)
        }
        CellValue::DateTime(_) => Cell::Blank,
    }
}

/// Evaluated rows.
struct Evaluated<'a>(&'a [Vec<Out>]);

impl lines::Rows for Evaluated<'_> {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, row: usize, column: usize) -> Cell<'_> {
        match self.0.get(row).and_then(|r| r.get(column)) {
            Some(Out::Num(x)) => Cell::Num(*x),
            Some(Out::Cell(c)) => line_cell(c),
            Some(o @ Out::Large(_)) => out_num(o).map_or(Cell::Blank, Cell::Num),
            _ => Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.0
            .get(row)
            .and_then(|r| r.get(column))
            .map_or(Value::Null, out_json)
    }
}

/// Rows as the data gives them.
struct Written<'a> {
    rows: &'a [Value],
    /// Whether each column holds dates.
    dates: Vec<bool>,
}

impl lines::Rows for Written<'_> {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn cell(&self, row: usize, column: usize) -> Cell<'_> {
        match self.rows.get(row).and_then(|r| r.get(column)) {
            Some(Value::Number(n)) => n.as_f64().map_or(Cell::Blank, Cell::Num),
            Some(Value::Bool(b)) => Cell::Bool(*b),
            Some(x @ Value::String(t)) => {
                let date = self.dates.get(column) == Some(&true);
                match forecast::axis_value(x).filter(|_| date) {
                    Some(d) => Cell::Date((d * 86_400.0).round() as i64),
                    None => Cell::Text(t),
                }
            }
            _ => Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.rows
            .get(row)
            .and_then(|r| r.get(column))
            .cloned()
            .unwrap_or(Value::Null)
    }
}

/// The lines of `v`, whose values "Show value as" or visual calculations changed after the
/// evaluation: from every row (`every`, or the rows of its data `d` when they are all there), else
/// the lines that follow such a value are said to read the first rows only.
pub(super) fn add_changed(
    d: &mut Value,
    v: &Visual,
    (model, ends): (Option<&SemanticModel>, &[(&'static str, f64)]),
    every: Option<&ColumnRows>,
) {
    let (Some(asked), Some(o)) = (asked(v, model, ends), d.as_object_mut()) else {
        return;
    };
    let columns: Vec<Value> = o
        .get("columns")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // fields that a field parameter replaced are not the data's
    if columns.len() != v.fields.len() || o.get("status").and_then(Value::as_str) != Some("ok") {
        return;
    }
    let total = o.get("total_rows").and_then(Value::as_u64);
    let every = every.filter(|e| total.is_some_and(|t| usize::try_from(t).is_ok_and(|t| t <= e.len())));
    if every.is_none() && o.get("truncated").and_then(Value::as_bool) != Some(false) {
        let mut changed = shown_as(v);
        changed.extend((0..columns.len()).filter(|i| {
            columns
                .get(*i)
                .and_then(|c| c.get("kind"))
                .and_then(Value::as_str)
                == Some("visual_calculation")
        }));
        let limits = asked
            .kinds_of(&changed)
            .into_iter()
            .filter_map(Limit::of_rows)
            .collect();
        put_limits(o, limits);
        return;
    }
    let dates = columns
        .iter()
        .map(|c| {
            c.get("data_type").and_then(Value::as_str).is_some_and(|t| {
                let t = t.to_ascii_lowercase();
                t.contains("date") || t.contains("time")
            })
        })
        .collect();
    let rows = o
        .get("rows")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let made = match every {
        Some(e) => lines::of_rows(&asked, &columns, &[], e),
        None => lines::of_rows(&asked, &columns, &[], &Written { rows, dates }),
    };
    let Some(l) = made else {
        o.remove(LINES);
        return;
    };
    put_limits(o, cut(&asked, columns.len(), &l));
    o.insert(LINES.into(), l);
}

/// `data.anomalies`: `{column, sensitivity, estimate: "bicraft", expected, low, high, anomaly}`,
/// one value per row given (null where the series has none), or the code of the limit.
fn anomalies(rows: &[Vec<Out>], cap: usize, spec: &AnomalySpec) -> Result<Value, &'static str> {
    if rows.len() > bicraft_render::anomaly::MAX_POINTS {
        return Err("anomaly_many");
    }
    let vals: Vec<Option<f64>> = rows
        .iter()
        .map(|r| r.get(spec.series).and_then(out_num))
        .collect();
    let est = bicraft_render::anomaly::detect(&vals, spec.sensitivity);
    if est.is_empty() {
        return Err("anomaly_few");
    }
    let col = |f: &dyn Fn(&bicraft_render::anomaly::Expected) -> Value| -> Value {
        Value::Array(
            est.iter()
                .take(cap)
                .map(|e| e.as_ref().map_or(Value::Null, f))
                .collect(),
        )
    };
    Ok(json!({
        "column": spec.series,
        "sensitivity": num_json(spec.sensitivity),
        "estimate": "bicraft",
        "expected": col(&|e| num_json(e.expected)),
        "low": col(&|e| num_json(e.low)),
        "high": col(&|e| num_json(e.high)),
        "anomaly": col(&|e| json!(e.anomaly)),
    }))
}

/// `data.forecast`: `{column, estimate: "bicraft", confidence, series: [{legend?, from: {at,
/// value}, steps: [{at, value, low, high}], used, missing, alpha, beta, gamma, sigma}]}`, a
/// series per legend value, and the codes of the limits met.
fn forecasts(rows: &[Vec<Out>], v: &Visual, spec: &ForecastSpec) -> (Option<Value>, Vec<&'static str>) {
    let at = |r: &str| v.fields.iter().position(|b| b.role.eq_ignore_ascii_case(r));
    let Ok(params) = spec.params else {
        return (None, Vec::new());
    };
    let Some(ci) = at("Category") else {
        return (None, vec!["forecast_axis"]);
    };
    let li = at("Series");
    let date = rows
        .iter()
        .any(|r| matches!(r.get(ci), Some(Out::Cell(CellValue::DateTime(_)))));
    // each legend value's points, in the order they are met
    let mut series: Vec<(Value, Vec<(f64, f64)>)> = Vec::new();
    let mut place: HashMap<String, usize> = HashMap::new();
    let mut more = false;
    for r in rows {
        let (Some(x), Some(y)) = (
            r.get(ci).and_then(|o| match o {
                Out::Num(x) => Some(*x),
                Out::Cell(c) => as_num(c),
                Out::Blank | Out::Large(_) | Out::Wrong(_) => None,
            }),
            r.get(spec.series).and_then(out_num),
        ) else {
            continue;
        };
        let legend = li.and_then(|i| r.get(i)).map_or(Value::Null, out_json);
        let k = match place.get(&legend.to_string()) {
            Some(k) => *k,
            None if series.len() >= MAX_SERIES => {
                more = true;
                continue;
            }
            None => {
                place.insert(legend.to_string(), series.len());
                series.push((legend, Vec::new()));
                series.len().saturating_sub(1)
            }
        };
        if let Some(s) = series.get_mut(k) {
            s.1.push((x, y));
        }
    }
    let mut out: Vec<Value> = Vec::new();
    let mut refused: Vec<&'static str> = Vec::new();
    for (legend, points) in &series {
        match forecast::forecast(points, date, &params) {
            Ok(f) => out.push(series_json(li.map(|_| legend), &f, date)),
            Err(e) => refused.push(match e {
                Refusal::FewPoints => "forecast_few",
                Refusal::ManyPoints => "forecast_many",
                Refusal::Uneven => "forecast_uneven",
            }),
        }
    }
    if out.is_empty() {
        let code = refused.first().copied().unwrap_or("forecast_few");
        return (None, vec![code]);
    }
    let mut codes = Vec::new();
    if !refused.is_empty() {
        codes.push("forecast_some");
    }
    if more {
        codes.push("forecast_series");
    }
    let f = json!({
        "column": spec.series,
        "estimate": "bicraft",
        "confidence": num_json(params.confidence),
        "series": out,
    });
    (Some(f), codes)
}

fn series_json(legend: Option<&Value>, f: &Forecast, date: bool) -> Value {
    let at = |x: f64| {
        if date {
            cell_json(&CellValue::DateTime(x))
        } else {
            num_json(x)
        }
    };
    let steps: Vec<Value> = f
        .steps
        .iter()
        .map(|s| {
            json!({"at": at(s.x), "value": num_json(s.value), "low": num_json(s.low),
                   "high": num_json(s.high)})
        })
        .collect();
    let mut o = Map::new();
    if let Some(l) = legend {
        o.insert("legend".into(), l.clone());
    }
    o.insert(
        "from".into(),
        json!({"at": at(f.from.0), "value": num_json(f.from.1)}),
    );
    o.insert("steps".into(), Value::Array(steps));
    o.insert("used".into(), json!(f.used));
    o.insert("missing".into(), json!(f.missing));
    for (k, x) in [
        ("alpha", f.model.alpha),
        ("beta", f.model.beta),
        ("gamma", f.model.gamma),
        ("sigma", f.model.sigma),
    ] {
        o.insert(k.into(), num_json(x));
    }
    Value::Object(o)
}

#[cfg(test)]
#[path = "preview_analytics_tests.rs"]
mod tests;
