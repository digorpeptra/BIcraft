//! `visual.analyze`: analyze a data point of a visual (docs/dev/analyze-point.md). Two analyses,
//! both BIcraft's own method, never presented as Power BI's result:
//!
//! - **change** (a point on a date or number axis): the point is compared with the previous
//!   point of its axis; each candidate field is scored by how much of the change one of its
//!   members carries (its member's change in the direction of the total change, over the sum of
//!   every member's absolute change);
//! - **distribution** (a point on any axis): each candidate field's share of the measure under
//!   the point is compared with its share under the visual's other points (the mean of their
//!   shares); the score is the total variation distance of the two.
//!
//! `visual.explain_anomaly` explains a point a line chart's anomaly detection flags with the same
//! change score, against the value the detection expected for each member (or against the previous
//! point).
//!
//! Every number comes from grouped queries through the preview evaluator
//! ([`crate::preview::grouped_rows`]), so the report's, the page's and the visual's filters,
//! the reader's slicer selections and the model's relationships apply as in the visual.
//! Bounded: at most [`MAX_CANDIDATES`] fields, [`MAX_MEMBERS`] members each, [`MAX_ROWS`] rows a
//! query, and a time budget ([`BUDGET`]); what is left out is listed in `skipped`.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Page, Report, Visual};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};
use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;
use crate::refs::is_value_field;

/// Most candidate fields analysed.
const MAX_CANDIDATES: usize = 40;
/// Most members a candidate field may have.
const MAX_MEMBERS: usize = 100;
/// Most rows one grouped query may return.
const MAX_ROWS: usize = 20_000;
/// Candidates returned when `top` is not given.
const DEFAULT_TOP: u64 = 10;
/// Most candidates returned.
const MAX_TOP: u64 = 100;
/// Time the whole analysis may take.
const BUDGET: Duration = Duration::from_secs(60);
/// Columns whose pairs are scored (`pairs: true`): the best ones scored as categories.
const PAIR_FIELDS: usize = 4;
/// Ranges a numeric column is grouped into by default, and at most.
const DEFAULT_BINS: u64 = 5;
const MAX_BINS: u64 = 20;

/// Which analysis runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Change,
    Distribution,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Change => "change",
            Kind::Distribution => "distribution",
        }
    }
}

fn sequential(ty: DataType) -> bool {
    matches!(
        ty,
        DataType::Int64 | DataType::Double | DataType::Decimal | DataType::DateTime
    )
}

/// Whether two cell values are the same member (texts as [`Spellings`] made them one).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Null, Value::String(s)) | (Value::String(s), Value::Null) => s.is_empty(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        _ => a == b,
    }
}

/// The order of two axis values (numbers, or ISO date texts).
fn order(a: &Value, b: &Value) -> Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => match (a.as_str(), b.as_str()) {
            (Some(x), Some(y)) => x.cmp(y),
            // blanks first
            _ => a.is_null().cmp(&b.is_null()).reverse(),
        },
    }
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(0.0)
}

fn column(t: &str, c: &str) -> FieldRef {
    FieldRef::Column {
        table: t.to_string(),
        column: c.to_string(),
    }
}

/// The visual's first value: a measure or an aggregated column outside the tooltips.
fn measure_of(v: &Visual) -> Option<FieldRef> {
    v.fields
        .iter()
        .filter(|b| !b.role.eq_ignore_ascii_case("Tooltips"))
        .map(|b| &b.field)
        .find(|f| is_value_field(f))
        .cloned()
}

/// The measure analyzed: `measure` (a measure or an aggregated column of the model), else the
/// visual's first value.
fn chosen_measure(model: &SemanticModel, v: &Visual, p: &Value) -> Result<FieldRef, String> {
    match p.get("measure").filter(|x| !x.is_null()) {
        Some(m) => {
            let text = m.as_str().ok_or(
                "`measure` must be a measure like [Total] or an aggregation like Sum(Sales[Amount])",
            )?;
            let r = crate::refs::resolve_field(Some(model), text)?;
            if !is_value_field(&r.field) {
                return Err(format!(
                    "`{text}` is a column: `measure` takes a measure or an aggregated column"
                ));
            }
            Ok(r.field)
        }
        None => measure_of(v).ok_or_else(|| {
            format!(
                "visual `{}` shows no measure or aggregated value: there is nothing to analyze",
                v.name
            )
        }),
    }
}

/// The data type of the column `f` (`None`: not a column of the model).
fn column_type(model: &SemanticModel, f: &FieldRef) -> Option<DataType> {
    let FieldRef::Column { table, column } = f else {
        return None;
    };
    model
        .tables
        .iter()
        .find(|t| t.name.eq_ignore_ascii_case(table))?
        .columns
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(column))
        .map(|c| c.data_type)
}

/// The columns `measure` reads: an aggregation's column, or the columns a measure's DAX names
/// (`T[C]` or `'T'[C]`, spaces ignored). They explain the measure by definition, so they are no
/// candidates.
fn measure_columns(model: &SemanticModel, measure: &FieldRef) -> Vec<FieldRef> {
    let compact = |s: &str| -> String {
        s.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect()
    };
    match measure {
        FieldRef::Aggregation { table, column: c, .. } => vec![column(table, c)],
        FieldRef::Measure { table, measure } => {
            let Some(expr) = model
                .tables
                .iter()
                .filter(|t| t.name.eq_ignore_ascii_case(table))
                .flat_map(|t| t.measures.iter())
                .find(|m| m.name.eq_ignore_ascii_case(measure))
                .map(|m| compact(&m.expression))
            else {
                return Vec::new();
            };
            let mut out = Vec::new();
            for t in &model.tables {
                let tn = compact(&t.name);
                for c in &t.columns {
                    let cn = compact(&c.name);
                    if expr.contains(&format!("{tn}[{cn}]")) || expr.contains(&format!("'{tn}'[{cn}]")) {
                        out.push(column(&t.name, &c.name));
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// The default candidates: every visible column of the model but the point's and the columns the
/// measure reads; decimal columns (amounts rather than categories) only when `decimals` (they
/// are then grouped into bins).
fn default_candidates(
    model: &SemanticModel,
    point: &[FieldRef],
    measure: &FieldRef,
    decimals: bool,
) -> Vec<FieldRef> {
    let read = measure_columns(model, measure);
    let mut out = Vec::new();
    for t in &model.tables {
        for c in &t.columns {
            if c.is_hidden
                || c.is_row_number()
                || c.data_type == DataType::Binary
                || (!decimals && matches!(c.data_type, DataType::Double | DataType::Decimal))
            {
                continue;
            }
            let is = |f: &FieldRef| same_field_column(f, &t.name, &c.name);
            if !point.iter().any(is) && !read.iter().any(is) {
                out.push(column(&t.name, &c.name));
            }
        }
    }
    out
}

/// The candidates named by `fields`: columns of the model, and with `measures` measures and
/// aggregated columns too (not `measure` itself).
fn named_candidates(
    model: &SemanticModel,
    v: &Value,
    measures: Option<&FieldRef>,
) -> Result<Vec<Cand>, String> {
    let list = v
        .as_array()
        .ok_or("`fields` must be a list of columns like Product[Color]")?;
    if list.is_empty() || list.len() > MAX_CANDIDATES {
        return Err(format!("`fields` names 1 to {MAX_CANDIDATES} fields"));
    }
    let mut out = Vec::new();
    for x in list {
        let text = x
            .as_str()
            .ok_or("each entry of `fields` must be a field like Product[Color]")?;
        let r = crate::refs::resolve_field(Some(model), text)?;
        let c = match (&r.field, measures) {
            (FieldRef::Column { .. }, _) => Cand::Column(r.field),
            (f, Some(m)) if is_value_field(f) => {
                if f == m {
                    return Err(format!(
                        "`{text}` is the measure analyzed: it cannot explain itself"
                    ));
                }
                Cand::Measure(r.field)
            }
            _ => {
                return Err(format!(
                    "`{text}` is not a column: only columns can explain a point"
                ));
            }
        };
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

/// A candidate: a column (grouped into bins when it is numeric with many values), another
/// measure, or a pair of columns.
#[derive(Debug, Clone, PartialEq)]
enum Cand {
    Column(FieldRef),
    Measure(FieldRef),
    Pair(FieldRef, FieldRef),
}

impl Cand {
    fn name(&self) -> String {
        match self {
            Cand::Column(f) | Cand::Measure(f) => crate::refs::field_text(f),
            Cand::Pair(a, b) => format!("{}, {}", crate::refs::field_text(a), crate::refs::field_text(b)),
        }
    }

    fn fields(&self) -> Vec<String> {
        match self {
            Cand::Column(f) | Cand::Measure(f) => vec![crate::refs::field_text(f)],
            Cand::Pair(a, b) => vec![crate::refs::field_text(a), crate::refs::field_text(b)],
        }
    }
}

/// The texts read, each value of a column spelled as first read: two spellings of one value (as
/// the model stores texts) are then equal texts, two values the language keeps apart are not.
struct Spellings {
    keys: TextStorage,
    /// Per column: each spelling read, and the first one of each value.
    read: RefCell<HashMap<String, ColumnSpellings>>,
}

#[derive(Default)]
struct ColumnSpellings {
    seen: HashMap<String, String>,
    first: HashMap<EquivalenceKey, String>,
}

impl Spellings {
    fn new(model: &SemanticModel) -> Spellings {
        Spellings {
            keys: crate::datasrc::relationship_keys(model),
            read: RefCell::default(),
        }
    }

    /// Spells `v`, a value of column `f`, as first read.
    fn spell(&self, f: &FieldRef, v: &mut Value) {
        let Value::String(s) = v else {
            return;
        };
        let mut read = self.read.borrow_mut();
        let of = read.entry(crate::refs::field_text(f)).or_default();
        if let Some(t) = of.seen.get(s.as_str()) {
            s.clone_from(t);
            return;
        }
        let first = of
            .first
            .entry(self.keys.equivalence_key(s))
            .or_insert_with(|| s.clone())
            .clone();
        of.seen.insert(s.clone(), first.clone());
        *s = first;
    }
}

/// Where the queries run.
struct Scope<'a> {
    texts: Spellings,
    s: &'a Session,
    report: &'a Report,
    page: &'a Page,
    v: &'a Visual,
    measure: &'a FieldRef,
}

impl Scope<'_> {
    /// Rows of `groups` then the measure; `Err` says why there are none.
    fn rows(&self, groups: &[FieldRef]) -> Result<Vec<Vec<Value>>, String> {
        self.rows_of(self.v, groups, std::slice::from_ref(self.measure))
    }

    /// Rows of `groups` then `values`, under the filters of `v` (the visual, or a copy of it with
    /// one more filter).
    fn rows_of(
        &self,
        v: &Visual,
        groups: &[FieldRef],
        values: &[FieldRef],
    ) -> Result<Vec<Vec<Value>>, String> {
        let d = crate::preview::grouped_rows(self.s, self.report, self.page, v, groups, values, MAX_ROWS);
        match d.get("status").and_then(Value::as_str) {
            Some("ok") => {}
            Some("no_rows") => return Ok(Vec::new()),
            _ => {
                return Err(d
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("the data could not be evaluated")
                    .to_string());
            }
        }
        if d.get("truncated").and_then(Value::as_bool) == Some(true) {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
        let mut rows: Vec<Vec<Value>> = d
            .get("rows")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(|x| x.as_array().cloned()).collect())
            .unwrap_or_default();
        for (f, x) in rows.iter_mut().flat_map(|r| groups.iter().zip(r)) {
            self.texts.spell(f, x);
        }
        Ok(rows)
    }
}

/// `top`: how many candidates are returned.
fn top_of(p: &Value) -> Result<u64, String> {
    match p.get("top") {
        None | Some(Value::Null) => Ok(DEFAULT_TOP),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_TOP).contains(n))
            .ok_or_else(|| format!("`top` must be a whole number from 1 to {MAX_TOP}")),
    }
}

/// `bins`: how many ranges a numeric column is grouped into (0: none).
fn bins_of(p: &Value) -> Result<u64, String> {
    match p.get("bins") {
        None | Some(Value::Null) => Ok(DEFAULT_BINS),
        Some(v) => v
            .as_u64()
            .filter(|n| *n == 0 || (2..=MAX_BINS).contains(n))
            .ok_or_else(|| format!("`bins` must be 0 (no bins) or a whole number from 2 to {MAX_BINS}")),
    }
}

/// One scored candidate.
struct Scored {
    field: String,
    score: f64,
    row: Value,
    /// A column scored as categories (it may form pairs).
    pairable: Option<FieldRef>,
}

/// A number as a bin's edge is shown: at most 4 decimals, no trailing zeros.
fn edge_text(x: f64) -> String {
    let t = format!("{:.4}", round(x));
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.to_string() }
}

/// What one analysis compares (see the module docs).
struct Ctx<'a> {
    scope: Scope<'a>,
    model: &'a SemanticModel,
    point: &'a [crate::interact::Pv],
    point_cols: Vec<FieldRef>,
    axis: usize,
    x0: Value,
    kind: Kind,
    /// The previous point and the measure there (`change`).
    previous: Option<(Value, f64)>,
    current: f64,
    /// The other points' axis values (`distribution`).
    others: Vec<Value>,
    bins: u64,
}

impl Ctx<'_> {
    /// Whether a row has the point's other columns (a legend value).
    fn fixed(&self, row: &[Value]) -> bool {
        self.point
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.axis)
            .all(|(i, x)| row.get(i).is_some_and(|c| same(c, &x.value)))
    }

    /// The rows of the point's columns, `f` grouped into bins, then the measure: `f` is cut into
    /// `bins` equal ranges between its smallest and largest value under the visual's filters,
    /// and the measure of each range is evaluated with that range as one more filter of the
    /// visual. Blanks are in no range. `int`: whole-number edges.
    fn binned_rows(&self, f: &FieldRef, int: bool) -> Result<(Vec<Vec<Value>>, Value), String> {
        let text = crate::refs::field_text(f);
        let filtered = crate::visual_props::filter_fields(self.scope.v.filter_config.as_ref());
        if filtered.iter().any(|x| x == f) {
            return Err("the visual filters this column: it is not grouped into bins".into());
        }
        let agg = |func: &str| {
            crate::refs::resolve_field(Some(self.model), &format!("{func}({text})")).map(|r| r.field)
        };
        let ends = self
            .scope
            .rows_of(self.scope.v, &[], &[agg("Min")?, agg("Max")?])?;
        let row = ends.first().ok_or("no value to group into bins")?;
        let (Some(lo), Some(hi)) = (
            row.first().and_then(Value::as_f64).filter(|x| x.is_finite()),
            row.get(1).and_then(Value::as_f64).filter(|x| x.is_finite()),
        ) else {
            return Err("no value to group into bins".into());
        };
        if hi <= lo {
            return Err("fewer than two values under the points".into());
        }
        let n = self.point_cols.len();
        let edge = |i: u64| {
            let x = lo + (hi - lo) * i as f64 / self.bins as f64;
            if int { x.ceil() } else { x }
        };
        let typed = |x: f64| if int { json!(x as i64) } else { json!(x) };
        let mut out = Vec::new();
        let mut used = 0u64;
        for b in 0..self.bins {
            let last = b + 1 == self.bins;
            let (a, z) = (edge(b), if last { hi } else { edge(b + 1) });
            if !last && a >= z {
                continue;
            }
            let conditions = if last {
                json!([{"op": ">=", "value": typed(a)}, {"op": "<=", "value": typed(z)}])
            } else {
                json!([{"op": ">=", "value": typed(a)}, {"op": "<", "value": typed(z)}])
            };
            let mut v = self.scope.v.clone();
            crate::visual_props::add_filter(
                &mut v,
                json!({"field": text, "conditions": conditions, "logic": "and"}),
                Some(self.model),
            )?;
            let label = json!(format!("{} – {}", edge_text(a), edge_text(z)));
            for mut r in self
                .scope
                .rows_of(&v, &self.point_cols, std::slice::from_ref(self.scope.measure))?
            {
                if r.len() > n {
                    r.insert(n, label.clone());
                    out.push(r);
                }
            }
            used += 1;
        }
        Ok((out, json!({"bins": used, "low": lo, "high": hi})))
    }

    /// Scores one candidate.
    fn score(&self, cand: &Cand) -> Result<Scored, String> {
        let name = cand.name();
        let n = self.point_cols.len();
        let mut binned = None;
        let rows: Vec<Vec<Value>> = match cand {
            Cand::Measure(m) => return self.score_measure(&name, m),
            Cand::Column(f) => {
                // a bin or group column already holds ranges: never cut into bins again
                let grouped = matches!(f, FieldRef::Column { table, column }
                    if crate::groups::is_group_column(self.model, table, column));
                let ty = column_type(self.model, f).filter(|_| !grouped);
                let int = ty == Some(DataType::Int64);
                let decimal = matches!(ty, Some(DataType::Double | DataType::Decimal));
                if decimal && self.bins > 0 {
                    let (r, meta) = self.binned_rows(f, false)?;
                    binned = Some(meta);
                    r
                } else {
                    let mut groups = self.point_cols.clone();
                    groups.push(f.clone());
                    match self.scope.rows(&groups) {
                        Ok(r) => {
                            let many = {
                                let mut ms: Vec<&Value> = Vec::new();
                                for row in r.iter().filter(|r| self.fixed(r)) {
                                    let m = row.get(n).unwrap_or(&Value::Null);
                                    if !ms.iter().any(|x| same(x, m)) {
                                        ms.push(m);
                                    }
                                    if ms.len() > MAX_MEMBERS {
                                        break;
                                    }
                                }
                                ms.len() > MAX_MEMBERS
                            };
                            if many && int && self.bins > 0 {
                                let (r, meta) = self.binned_rows(f, true)?;
                                binned = Some(meta);
                                r
                            } else {
                                r
                            }
                        }
                        Err(e) if int && self.bins > 0 && e.starts_with("more than") => {
                            let (r, meta) = self.binned_rows(f, true)?;
                            binned = Some(meta);
                            r
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            Cand::Pair(a, b) => {
                let mut groups = self.point_cols.clone();
                groups.push(a.clone());
                groups.push(b.clone());
                self.scope
                    .rows(&groups)?
                    .into_iter()
                    .map(|mut r| {
                        if r.len() > n + 1 {
                            let pair: Vec<Value> = r.drain(n..n + 2).collect();
                            r.insert(n, Value::Array(pair));
                        }
                        r
                    })
                    .collect()
            }
        };
        let rows: Vec<&Vec<Value>> = rows.iter().filter(|r| self.fixed(r)).collect();
        let member = |r: &Vec<Value>| r.get(n).cloned().unwrap_or(Value::Null);
        let mut members: Vec<Value> = Vec::new();
        for r in &rows {
            let m = member(r);
            if !members.iter().any(|x| same(x, &m)) {
                members.push(m);
            }
        }
        if members.len() > MAX_MEMBERS {
            return Err(format!("more than {MAX_MEMBERS} values"));
        }
        if members.len() < 2 {
            return Err("fewer than two values under the points".into());
        }
        // the measure of each member at axis value x (summed: a bin's rows are one member)
        let axis = self.axis;
        let cell = |x: &Value, m: &Value| -> f64 {
            rows.iter()
                .filter(|r| r.get(axis).is_some_and(|c| same(c, x)) && same(&member(r), m))
                .map(|r| num(r.get(n + 1)))
                .sum()
        };
        let mut sc = match (&self.kind, &self.previous) {
            (Kind::Change, Some((prev, before))) => score_change(
                &name,
                &members,
                |m| (cell(&self.x0, m), cell(prev, m)),
                (self.current, *before),
            )?,
            _ => score_distribution(&name, &members, &self.x0, &self.others, &cell)?,
        };
        let kind = match (cand, &binned) {
            (Cand::Pair(..), _) => "pair",
            (_, Some(_)) => "binned",
            _ => "column",
        };
        if let Some(o) = sc.row.as_object_mut() {
            o.insert("kind".into(), json!(kind));
            o.insert("fields".into(), json!(cand.fields()));
            if let Some(b) = binned {
                o.insert("bins".into(), b);
            }
        }
        if kind == "column"
            && let Cand::Column(f) = cand
        {
            sc.pairable = Some(f.clone());
        }
        Ok(sc)
    }

    /// Scores another measure: for a change, how far it moved between the two points (its change
    /// over the sum of its two values' sizes, 0 to 1); for a distribution, how far its ratio to
    /// the analyzed measure at the point is from that ratio's mean over the other points (their
    /// difference over the sum of their sizes, 0 to 1).
    fn score_measure(&self, name: &str, m: &FieldRef) -> Result<Scored, String> {
        let rows = self.scope.rows_of(
            self.scope.v,
            &self.point_cols,
            &[self.scope.measure.clone(), m.clone()],
        )?;
        let n = self.point_cols.len();
        let at = |x: &Value| -> Option<(f64, f64)> {
            rows.iter()
                .filter(|r| self.fixed(r))
                .find(|r| r.get(self.axis).is_some_and(|c| same(c, x)))
                .map(|r| (num(r.get(n)), num(r.get(n + 1))))
        };
        let rel = |a: f64, b: f64| {
            let size = a.abs() + b.abs();
            if size == 0.0 {
                0.0
            } else {
                ((a - b).abs() / size).clamp(0.0, 1.0)
            }
        };
        let (score, row) = match &self.previous {
            Some((prev, before)) => {
                let (_, c) = at(&self.x0).ok_or("the visual shows no value at this point")?;
                let (_, b) = at(prev).unwrap_or((0.0, 0.0));
                if c == b {
                    return Err("the measure did not change between the two points".into());
                }
                let total = self.current - before;
                (
                    rel(c, b),
                    json!({
                        "measure_current": c,
                        "measure_previous": b,
                        "measure_change": c - b,
                        "same_direction": (c - b).signum() == total.signum(),
                    }),
                )
            }
            None => {
                let ratio = |x: &Value| -> Option<f64> {
                    at(x).and_then(|(base, v)| (base != 0.0).then(|| v / base))
                };
                let here = ratio(&self.x0).ok_or("the measure analyzed is zero at this point")?;
                let rs: Vec<f64> = self.others.iter().filter_map(ratio).collect();
                if rs.is_empty() {
                    return Err("the other points have no value to compare with".into());
                }
                let mean = rs.iter().sum::<f64>() / rs.len() as f64;
                (
                    rel(here, mean),
                    json!({"ratio_at_point": round(here), "ratio_elsewhere": round(mean)}),
                )
            }
        };
        let mut out = json!({"field": name, "score": round(score), "kind": "measure", "fields": [name]});
        if let (Some(o), Value::Object(extra)) = (out.as_object_mut(), row) {
            o.extend(extra);
        }
        Ok(Scored {
            field: name.to_string(),
            score,
            row: out,
            pairable: None,
        })
    }
}

/// How the score `a` compares with `b`: two fields that explain as much, but for the last digits that the order of a sum leaves
/// (a source adds its numbers in an order of its own), come by their names.
fn better(a: f64, b: f64) -> Ordering {
    let place = |x: f64| (x * 1e9).round() + 0.0;
    place(a).total_cmp(&place(b))
}

/// `visual.analyze`; see the module docs.
pub(crate) fn visual_analyze(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page", "visual", "point", "kind", "fields", "top", "measure", "pairs", "bins",
        ],
    )?;
    let top = top_of(p)?;
    let bins = bins_of(p)?;
    let pairs = crate::params::opt_bool(p, "pairs")?.unwrap_or(false);
    let asked = match p.get("kind").and_then(|k| (!k.is_null()).then_some(k)) {
        None => None,
        Some(k) => match k.as_str() {
            Some("auto") => None,
            Some("change") => Some(Kind::Change),
            Some("distribution") => Some(Kind::Distribution),
            _ => return Err("`kind` must be \"auto\", \"change\" or \"distribution\"".into()),
        },
    };
    let base = crate::report::report_ref(s)?;
    let effective = crate::interact::effective_shown(s, &s.interactions, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let model = crate::commands::model(s)?;
    let (page, v) = crate::interact::find_visual(report, p)?;
    let mut point = match p.get("point").filter(|x| !x.is_null()) {
        Some(pt) => crate::interact::resolve_point(v, pt, Some(model))?,
        None => {
            return Err(
                "`point` is required: the data point to analyze, as view.interact `select` takes it".into(),
            );
        }
    };
    let measure = chosen_measure(model, v, p)?;
    // the axis: the point's first sequential column for a change, else its first column
    let seq = point.iter().position(|x| sequential(x.ty));
    let kind = match asked {
        Some(k) => k,
        None if seq.is_some() => Kind::Change,
        None => Kind::Distribution,
    };
    let axis = match kind {
        Kind::Change => seq.ok_or(
            "explaining a change needs a point on a date or number axis; this point's axis is \
             categorical (use kind \"distribution\")",
        )?,
        Kind::Distribution => 0,
    };
    let point_cols: Vec<FieldRef> = point.iter().map(|x| column(&x.table, &x.column)).collect();
    let candidates: Vec<Cand> = match p.get("fields").filter(|x| !x.is_null()) {
        Some(f) => named_candidates(model, f, Some(&measure))?,
        None => {
            let mut c: Vec<Cand> = default_candidates(model, &point_cols, &measure, bins > 0)
                .into_iter()
                .map(Cand::Column)
                .collect();
            // the visual's other values (tooltips too)
            for b in &v.fields {
                let m = Cand::Measure(b.field.clone());
                if is_value_field(&b.field) && b.field != measure && !c.contains(&m) {
                    c.push(m);
                }
            }
            c
        }
    };
    let scope = Scope {
        texts: Spellings::new(model),
        s,
        report,
        page,
        v,
        measure: &measure,
    };
    // the point's texts as the rows spell them
    let point_rows = scope.rows(&point_cols)?;
    for (f, x) in point_cols.iter().zip(&mut point) {
        scope.texts.spell(f, &mut x.value);
    }
    let Some(x0) = point.get(axis).map(|x| x.value.clone()) else {
        return Err("the point has no value".into());
    };
    let mut ctx = Ctx {
        scope,
        model,
        point: &point,
        point_cols,
        axis,
        x0,
        kind,
        previous: None,
        current: 0.0,
        others: Vec::new(),
        bins,
    };
    let axis_rows: Vec<Vec<Value>> = point_rows.into_iter().filter(|r| ctx.fixed(r)).collect();
    let n = ctx.point_cols.len();
    let total_at = |x: &Value| -> Option<f64> {
        axis_rows
            .iter()
            .find(|r| r.get(axis).is_some_and(|c| same(c, x)))
            .map(|r| num(r.get(n)))
    };
    let current = total_at(&ctx.x0).ok_or("the visual shows no value at this point")?;
    let mut others: Vec<Value> = axis_rows
        .iter()
        .filter_map(|r| r.get(axis).cloned())
        .filter(|x| !same(x, &ctx.x0))
        .collect();
    match kind {
        Kind::Change => {
            others.retain(|x| !x.is_null() && order(x, &ctx.x0) == Ordering::Less);
            others.sort_by(order);
            let prev = others
                .pop()
                .ok_or("the point is the first on its axis: there is no previous point to compare with")?;
            let before = total_at(&prev).unwrap_or(0.0);
            if current == before {
                return Err(
                    "the point has the same value as the previous one: there is no change to explain".into(),
                );
            }
            ctx.previous = Some((prev, before));
        }
        Kind::Distribution => {
            if others.is_empty() {
                return Err("the visual has no other point to compare this one with".into());
            }
        }
    }
    ctx.current = current;
    ctx.others = others;
    let start = Instant::now();
    let mut scored: Vec<Scored> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut considered = 0usize;
    let run = |list: &[Cand], scored: &mut Vec<Scored>, skipped: &mut Vec<Value>, considered: &mut usize| {
        for (i, c) in list.iter().enumerate() {
            let name = c.name();
            if i >= MAX_CANDIDATES {
                skipped.push(
                    json!({"field": name, "reason": format!("past the first {MAX_CANDIDATES} fields")}),
                );
                continue;
            }
            if start.elapsed() > BUDGET {
                skipped.push(json!({"field": name, "reason": "not reached within the time budget"}));
                continue;
            }
            *considered += 1;
            match ctx.score(c) {
                Ok(sc) => scored.push(sc),
                Err(reason) => skipped.push(json!({"field": name, "reason": reason})),
            }
        }
    };
    run(&candidates, &mut scored, &mut skipped, &mut considered);
    if pairs {
        // the pairs of the best columns scored as categories
        let mut best: Vec<&Scored> = scored.iter().filter(|x| x.pairable.is_some()).collect();
        best.sort_by(|a, b| better(b.score, a.score).then_with(|| a.field.cmp(&b.field)));
        let cols: Vec<FieldRef> = best
            .iter()
            .take(PAIR_FIELDS)
            .filter_map(|x| x.pairable.clone())
            .collect();
        let mut list = Vec::new();
        for (i, a) in cols.iter().enumerate() {
            for b in cols.iter().skip(i + 1) {
                list.push(Cand::Pair(a.clone(), b.clone()));
            }
        }
        run(&list, &mut scored, &mut skipped, &mut considered);
    }
    scored.sort_by(|a, b| better(b.score, a.score).then_with(|| a.field.cmp(&b.field)));
    let found = scored.len();
    let list: Vec<Value> = scored
        .into_iter()
        .take(usize::try_from(top).unwrap_or(usize::MAX))
        .map(|x| x.row)
        .collect();
    let mut out = json!({
        "page": page.name,
        "visual": v.name,
        "kind": kind.name(),
        "measure": crate::refs::field_text(&measure),
        "axis": ctx.point_cols.get(axis).map(crate::refs::field_text),
        "point": point.iter().map(|x| json!({"table": x.table, "column": x.column, "value": x.value})).collect::<Vec<_>>(),
        "candidates": list,
        "found": found,
        "considered": considered,
        "skipped": skipped,
        "bins": bins,
        "pairs": pairs,
        "estimate": "BIcraft's own ranking of the model's fields (docs/analyze-point.md), not Power BI's result",
    });
    say_unread_filters(&mut out, s, report, page, v);
    if let (Some((prev, before)), Some(o)) = (ctx.previous.clone(), out.as_object_mut()) {
        let delta = current - before;
        o.insert(
            "change".into(),
            json!({
                "axis": ctx.point_cols.get(axis).map(crate::refs::field_text),
                "current": current,
                "previous_point": prev,
                "previous": before,
                "delta": delta,
                "direction": if delta > 0.0 { "increase" } else { "decrease" },
            }),
        );
    } else if let Some(o) = out.as_object_mut() {
        o.insert("value".into(), json!(current));
        o.insert("other_points".into(), json!(ctx.others.len()));
    }
    Ok(out)
}

/// The size of the visual `visual.add_analysis` adds when none is given.
const ADDED_SIZE: (f64, f64) = (480.0, 300.0);

/// A number parameter of `p`, when given.
fn opt_num(p: &Value, key: &str) -> Result<Option<f64>, String> {
    match p.get(key).filter(|x| !x.is_null()) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x >= 0.0)
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a number of pixels, 0 or more")),
    }
}

/// `visual.add_analysis`: runs [`visual_analyze`] and adds the explanation ranked `rank` to the
/// page as a new visual, in one edit (docs/dev/analyze-point.md "Add the explanation as a visual").
/// BIcraft's own choice of chart: a change shows the field's members at the previous point and
/// at the point (clustered columns, the axis as the legend, filtered to the two points); a
/// distribution shows the field's share under every point (100% stacked columns, the field as
/// the legend); another measure is shown beside the analyzed one by the axis. A pair is its first
/// field filtered to its second field's member; the point's other columns (a legend) filter the
/// visual to their values. A field grouped into bins is shown through a bin group column of as
/// many equal ranges (`column.group`), added in the same edit unless the table has it.
pub(crate) fn visual_add_analysis(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page", "visual", "point", "kind", "fields", "measure", "pairs", "bins", "rank", "x", "y",
            "width", "height",
        ],
    )?;
    // `None`: the best explanation a visual can show (not one grouped into bins)
    let asked = match p.get("rank").filter(|x| !x.is_null()) {
        None => None,
        Some(v) => Some(
            v.as_u64()
                .filter(|n| (1..=MAX_TOP).contains(n))
                .ok_or_else(|| format!("`rank` must be a whole number from 1 to {MAX_TOP}"))?,
        ),
    };
    let (x, y) = (opt_num(p, "x")?, opt_num(p, "y")?);
    let size = (
        opt_num(p, "width")?.unwrap_or(ADDED_SIZE.0),
        opt_num(p, "height")?.unwrap_or(ADDED_SIZE.1),
    );
    if size.0 < 1.0 || size.1 < 1.0 {
        return Err("`width` and `height` must be at least 1 pixel".into());
    }
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        for k in ["rank", "x", "y", "width", "height"] {
            o.remove(k);
        }
        o.insert("top".into(), json!(asked.unwrap_or(MAX_TOP)));
    }
    let a = visual_analyze(s, &q)?;
    let list = a
        .get("candidates")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let found = a.get("found").and_then(Value::as_u64).unwrap_or(0);
    let (rank, c) = match asked {
        Some(r) => {
            let idx = usize::try_from(r - 1).map_err(|_| "`rank` is too large".to_string())?;
            let c = list
                .get(idx)
                .cloned()
                .ok_or_else(|| format!("the analysis found {found} explanation(s): there is no rank {r}"))?;
            (r, c)
        }
        None => list
            .first()
            .map(|c| (1, c.clone()))
            .ok_or_else(|| format!("the analysis found {found} explanation(s)"))?,
    };
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let ckind = text(&c, "kind");
    let field = text(&c, "field");
    let fields: Vec<String> = c
        .get("fields")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let mut first = fields
        .first()
        .cloned()
        .ok_or("internal: an explanation without its field")?;
    // a field grouped into bins is shown through a bin group column (column.group) of as many
    // equal ranges between the column's own minimum and maximum: (table, column, bin column,
    // bins, whether the table already has it)
    let binned = if ckind == "binned" {
        let count = c
            .pointer("/bins/bins")
            .and_then(Value::as_u64)
            .filter(|n| *n >= 1)
            .ok_or("internal: a binned explanation without its number of bins")?;
        let model = crate::commands::model(s)?;
        let Some(FieldRef::Column { table, column: col }) = crate::refs::resolve_field(Some(model), &first)
            .ok()
            .map(|r| r.field)
        else {
            return Err(format!("internal: the binned field {first} is not a column"));
        };
        let name = format!("{col} ({count} bins)");
        let exists = model.table(&table).is_some_and(|t| {
            t.columns
                .iter()
                .any(|x| !x.is_row_number() && x.name.eq_ignore_ascii_case(&name))
        });
        first = crate::refs::field_text(&column(&table, &name));
        Some((table, col, name, count, exists))
    } else {
        None
    };
    let measure = text(&a, "measure");
    let axis = text(&a, "axis");
    let page = text(&a, "page");
    // the point's columns: the axis value, and the others as filters
    let mut at = Value::Null;
    let mut filters: Vec<Value> = Vec::new();
    for pt in a.get("point").and_then(Value::as_array).into_iter().flatten() {
        let f = crate::refs::field_text(&column(&text(pt, "table"), &text(pt, "column")));
        let value = pt.get("value").cloned().unwrap_or(Value::Null);
        if f == axis {
            at = value;
        } else {
            filters.push(json!({"field": f, "in": [value]}));
        }
    }
    let previous = a.pointer("/change/previous_point").cloned();
    if let Some(prev) = &previous {
        filters.push(json!({"field": axis, "in": [prev, at]}));
    }
    // a pair: its first field, filtered to its second field's member
    if ckind == "pair"
        && let (Some(second), Some(m)) = (fields.get(1), c.get("member").and_then(|m| m.get(1)))
    {
        filters.push(json!({"field": second, "in": [m]}));
    }
    let role = |r: &str, f: &str| json!({"role": r, "field": f});
    let (visual_type, bound) = match (previous.is_some(), ckind == "measure") {
        (_, true) => (
            "clusteredColumnChart",
            vec![role("Category", &axis), role("Y", &measure), role("Y", &first)],
        ),
        (true, false) => (
            "clusteredColumnChart",
            vec![
                role("Category", &first),
                role("Series", &axis),
                role("Y", &measure),
            ],
        ),
        (false, false) => (
            "hundredPercentStackedColumnChart",
            vec![
                role("Category", &axis),
                role("Series", &first),
                role("Y", &measure),
            ],
        ),
    };
    let shown = |v: &Value| match v {
        Value::String(t) => t.clone(),
        Value::Null => "(Blank)".to_string(),
        other => other.to_string(),
    };
    let title = match &previous {
        Some(prev) => format!("{measure} · {field} · {} → {}", shown(prev), shown(&at)),
        None => format!("{measure} · {field} · {axis}"),
    };
    let out = crate::parameters::atomic(s, |s| {
        if let Some((table, col, name, count, false)) = &binned {
            crate::groups::group(
                s,
                &json!({"table": table, "column": col, "name": name, "kind": "bin", "bin_count": count}),
            )?;
        }
        let (px, py) = match (x, y) {
            (Some(x), Some(y)) => (x, y),
            _ => {
                let r = crate::report::report_ref(s)?;
                let pg = r
                    .pages
                    .iter()
                    .find(|pg| pg.name == page)
                    .ok_or("internal: the page is gone")?;
                let (fx, fy) = crate::parameters::free_spot(pg, size);
                (x.unwrap_or(fx), y.unwrap_or(fy))
            }
        };
        let added = crate::report::visual_add(
            s,
            &json!({
                "page": page, "visual_type": visual_type, "x": px, "y": py,
                "width": size.0, "height": size.1, "fields": bound,
            }),
        )?;
        let name = added
            .get("visual")
            .and_then(Value::as_str)
            .ok_or("internal: the new visual has no name")?
            .to_string();
        for f in &filters {
            let mut q = f.clone();
            if let Some(o) = q.as_object_mut() {
                o.insert("page".into(), json!(page));
                o.insert("visual".into(), json!(name));
            }
            crate::visual_props::visual_filter(s, &q)?;
        }
        crate::visual_props::edit_visual(s, &json!({"page": page, "visual": name}), |_, _| {
            Ok(json!({"title": {"text": title, "show": true}}))
        })?;
        Ok(json!({"visual": name, "position": added.get("position")}))
    })?;
    Ok(json!({
        "page": page,
        "visual": out.get("visual"),
        "position": out.get("position"),
        "visual_type": visual_type,
        "title": title,
        "filters": filters,
        "analyzed": {"page": a.get("page"), "visual": a.get("visual"), "kind": a.get("kind"),
                      "measure": measure, "point": a.get("point")},
        "rank": rank,
        "explanation": c,
        "bin_column": binned.as_ref().map(|(table, col, name, count, exists)| json!({
            "column": crate::refs::field_text(&column(table, name)),
            "grouped_column": crate::refs::field_text(&column(table, col)),
            "bins": count,
            "added": !exists,
            "note": "equal ranges between the column's own minimum and maximum: they can differ from the analysis's ranges, taken under the analyzed visual's filters",
        })),
        "estimate": "BIcraft's own ranking and choice of chart (docs/analyze-point.md), not Power BI's result",
    }))
}

/// Most anomalies listed in `anomalies`.
const MAX_LISTED: usize = 100;

/// What an anomaly is compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compare {
    Expected,
    Previous,
}

/// `visual.explain_anomaly`: why a point the line chart's anomaly detection flags differs from
/// what was expected (docs/dev/analyze-point.md "Explain an anomaly"). BIcraft's own method: with
/// `compare: "expected"` (the default), each candidate field's members are run through the same
/// detection as the line ([`bicraft_render::anomaly::detect`]), and the field is scored as a
/// change is, with the member's expected value in place of the previous point's; with `compare:
/// "previous"`, the point is analyzed as [`visual_analyze`]'s change from the previous point.
pub(crate) fn visual_explain_anomaly(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "point", "compare", "fields", "top"])?;
    let top = top_of(p)?;
    let compare = match p.get("compare").filter(|x| !x.is_null()) {
        None => Compare::Expected,
        Some(c) => match c.as_str() {
            Some("expected") => Compare::Expected,
            Some("previous") => Compare::Previous,
            _ => return Err("`compare` must be \"expected\" or \"previous\"".into()),
        },
    };
    let base = crate::report::report_ref(s)?;
    let effective = crate::interact::effective_shown(s, &s.interactions, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let model = crate::commands::model(s)?;
    let (page, v) = crate::interact::find_visual(report, p)?;
    let spec = crate::visual_extras::anomaly_detection(v).ok_or_else(|| {
        format!(
            "visual `{}` does not find anomalies: turn on Find anomalies first (visual.analytics kind \
             anomaly_detection)",
            v.name
        )
    })?;
    if v.fields.iter().any(|b| b.role.eq_ignore_ascii_case("Series")) {
        return Err("anomalies are not detected on a line chart with a legend".into());
    }
    let measure = v
        .fields
        .get(spec.series)
        .map(|b| b.field.clone())
        .filter(|f| matches!(f, FieldRef::Measure { .. } | FieldRef::Aggregation { .. }))
        .ok_or("the anomaly detection's series is not a measure or an aggregated value")?;
    let (cat, axis) = v
        .fields
        .iter()
        .enumerate()
        .find(|(_, b)| b.role.eq_ignore_ascii_case("Category"))
        .and_then(|(i, b)| matches!(b.field, FieldRef::Column { .. }).then(|| (i, b.field.clone())))
        .ok_or("the line chart's axis is not a column: there is no point to explain")?;
    let scope = Scope {
        texts: Spellings::new(model),
        s,
        report,
        page,
        v,
        measure: &measure,
    };
    // the line's points in axis order, and the detection the chart draws
    let mut line = scope.rows(std::slice::from_ref(&axis))?;
    line.sort_by(|a, b| {
        order(
            a.first().unwrap_or(&Value::Null),
            b.first().unwrap_or(&Value::Null),
        )
    });
    let xs: Vec<Value> = line
        .iter()
        .map(|r| r.first().cloned().unwrap_or(Value::Null))
        .collect();
    let vals: Vec<Option<f64>> = line
        .iter()
        .map(|r| r.get(1).and_then(Value::as_f64).filter(|x| x.is_finite()))
        .collect();
    let est = bicraft_render::anomaly::detect(&vals, spec.sensitivity);
    if est.is_empty() {
        return Err(format!(
            "the line has fewer than {} values: no anomaly is detected",
            bicraft_render::anomaly::MIN_POINTS
        ));
    }
    let flagged: Vec<usize> = (0..xs.len())
        .filter(|i| est.get(*i).copied().flatten().is_some_and(|e| e.anomaly))
        .collect();
    // the point asked for, else the anomaly furthest outside its range
    let idx = match p.get("point").filter(|x| !x.is_null()) {
        Some(pt) => {
            let point = crate::interact::resolve_point(v, pt, Some(model))?;
            let mut x0 = point
                .iter()
                .find(|x| same_field_column(&axis, &x.table, &x.column))
                .map(|x| x.value.clone())
                .ok_or("the point has no value on the line chart's axis")?;
            scope.texts.spell(&axis, &mut x0);
            xs.iter()
                .position(|x| same(x, &x0))
                .ok_or("the visual shows no value at this point")?
        }
        None => {
            let outside = |i: &usize| -> f64 {
                match (est.get(*i).copied().flatten(), vals.get(*i).copied().flatten()) {
                    (Some(e), Some(y)) => {
                        let half = ((e.high - e.low) / 2.0).max(f64::MIN_POSITIVE);
                        ((y - e.expected).abs() / half).min(1e300)
                    }
                    _ => 0.0,
                }
            };
            flagged
                .iter()
                .copied()
                .max_by(|a, b| outside(a).total_cmp(&outside(b)))
                .ok_or("no point of the line is an anomaly at the detection's sensitivity")?
        }
    };
    let (Some(e), Some(current), Some(x0)) = (
        est.get(idx).copied().flatten(),
        vals.get(idx).copied().flatten(),
        xs.get(idx).cloned(),
    ) else {
        return Err("the visual shows no value at this point".into());
    };
    if !e.anomaly {
        return Err(format!(
            "the point at {x0} is not an anomaly: its value {current} is within the expected range {} to {}",
            round(e.low),
            round(e.high)
        ));
    }
    let deviation = current - e.expected;
    let anomaly = json!({
        "axis": crate::refs::field_text(&axis),
        "at": x0,
        "value": current,
        "expected": round(e.expected),
        "low": round(e.low),
        "high": round(e.high),
        "deviation": round(deviation),
        "direction": if deviation > 0.0 { "above" } else { "below" },
        "sensitivity": spec.sensitivity,
    });
    let listed: Vec<Value> = flagged
        .iter()
        .take(MAX_LISTED)
        .filter_map(|i| xs.get(*i).cloned())
        .collect();
    if compare == Compare::Previous {
        let mut q = json!({
            "page": page.name,
            "visual": v.name,
            "point": [{"c": cat, "v": x0}],
            "kind": "change",
            "top": top,
        });
        if let (Some(f), Some(o)) = (p.get("fields").filter(|x| !x.is_null()), q.as_object_mut()) {
            o.insert("fields".into(), f.clone());
        }
        let mut out = visual_analyze(s, &q)?;
        if let Some(o) = out.as_object_mut() {
            o.insert("compare".into(), json!("previous"));
            o.insert("anomaly".into(), anomaly);
            o.insert("anomalies".into(), Value::Array(listed));
            o.insert("estimate".into(), json!(ESTIMATE));
        }
        return Ok(out);
    }
    let axis_cols = vec![axis.clone()];
    let candidates = match p.get("fields").filter(|x| !x.is_null()) {
        Some(f) => named_candidates(model, f, None)?
            .into_iter()
            .filter_map(|c| match c {
                Cand::Column(f) => Some(f),
                _ => None,
            })
            .collect(),
        None => default_candidates(model, &axis_cols, &measure, false),
    };
    let start = Instant::now();
    let mut scored: Vec<Scored> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut considered = 0usize;
    for (i, f) in candidates.iter().enumerate() {
        let name = crate::refs::field_text(f);
        if i >= MAX_CANDIDATES {
            skipped.push(json!({"field": name, "reason": format!("past the first {MAX_CANDIDATES} fields")}));
            continue;
        }
        if start.elapsed() > BUDGET {
            skipped.push(json!({"field": name, "reason": "not reached within the time budget"}));
            continue;
        }
        considered += 1;
        let rows = match scope.rows(&[axis.clone(), f.clone()]) {
            Ok(r) => r,
            Err(e) => {
                skipped.push(json!({"field": name, "reason": e}));
                continue;
            }
        };
        let member = |r: &Vec<Value>| r.get(1).cloned().unwrap_or(Value::Null);
        let mut members: Vec<Value> = Vec::new();
        for r in &rows {
            let m = member(r);
            if !members.iter().any(|x| same(x, &m)) {
                members.push(m);
            }
        }
        if members.len() > MAX_MEMBERS {
            skipped.push(json!({"field": name, "reason": format!("more than {MAX_MEMBERS} values")}));
            continue;
        }
        if members.len() < 2 {
            skipped.push(json!({"field": name, "reason": "fewer than two values under the points"}));
            continue;
        }
        // each member's line over the chart's points (0 where it has no row), its value at the
        // anomaly and the value the same detection expects there
        let mut pairs: Vec<(f64, f64)> = Vec::with_capacity(members.len());
        for m in &members {
            let series: Vec<Option<f64>> = xs
                .iter()
                .map(|x| {
                    Some(
                        rows.iter()
                            .find(|r| r.first().is_some_and(|c| same(c, x)) && same(&member(r), m))
                            .map_or(0.0, |r| num(r.get(2))),
                    )
                })
                .collect();
            let at = series.get(idx).copied().flatten().unwrap_or(0.0);
            let expected = bicraft_render::anomaly::detect(&series, spec.sensitivity)
                .get(idx)
                .copied()
                .flatten()
                .map_or(at, |e| e.expected);
            pairs.push((at, expected));
        }
        let pair_of = |m: &Value| {
            members
                .iter()
                .position(|x| same(x, m))
                .and_then(|k| pairs.get(k).copied())
                .unwrap_or((0.0, 0.0))
        };
        match score_change(&name, &members, pair_of, (current, e.expected)) {
            Ok(mut sc) => {
                rename(&mut sc.row, "member_previous", "member_expected");
                rename(&mut sc.row, "member_change", "member_deviation");
                rename(&mut sc.row, "share_of_change", "share_of_deviation");
                scored.push(sc);
            }
            Err(reason) => skipped.push(json!({"field": name, "reason": reason})),
        }
    }
    scored.sort_by(|a, b| better(b.score, a.score).then_with(|| a.field.cmp(&b.field)));
    let found = scored.len();
    let list: Vec<Value> = scored
        .into_iter()
        .take(usize::try_from(top).unwrap_or(usize::MAX))
        .map(|x| x.row)
        .collect();
    let mut out = json!({
        "page": page.name,
        "visual": v.name,
        "compare": "expected",
        "measure": crate::refs::field_text(&measure),
        "anomaly": anomaly,
        "anomalies": listed,
        "candidates": list,
        "found": found,
        "considered": considered,
        "skipped": skipped,
        "estimate": ESTIMATE,
    });
    say_unread_filters(&mut out, s, report, page, v);
    Ok(out)
}

/// Says in `out`, the answer about visual `v`, that its figures leave out a filter that could not be read.
fn say_unread_filters(out: &mut Value, s: &Session, report: &Report, page: &Page, v: &Visual) {
    if let Some(why) = crate::preview::unread_filters(s, report, page, v) {
        out["warnings"] = json!([format!("some filters were not applied: {why}")]);
    }
}

/// How the explanations are labelled wherever they are shown.
const ESTIMATE: &str = "BIcraft's own explanation of BIcraft's own anomaly estimate \
                        (docs/analyze-point.md), not Power BI's result";

/// Whether `f` is the column `table[column]`.
fn same_field_column(f: &FieldRef, t: &str, c: &str) -> bool {
    matches!(f, FieldRef::Column { table, column }
        if table.eq_ignore_ascii_case(t) && column.eq_ignore_ascii_case(c))
}

/// Renames the key `from` of the object `row` to `to`.
fn rename(row: &mut Value, from: &str, to: &str) {
    if let Some(o) = row.as_object_mut()
        && let Some(x) = o.remove(from)
    {
        o.insert(to.into(), x);
    }
}

/// The change score of a field: its member whose change goes furthest in the direction of the
/// total change, that change over the sum of every member's absolute change.
fn score_change(
    name: &str,
    members: &[Value],
    at: impl Fn(&Value) -> (f64, f64),
    (current, before): (f64, f64),
) -> Result<Scored, String> {
    let total = current - before;
    let pairs: Vec<(f64, f64)> = members.iter().map(&at).collect();
    // a field that does not filter the measure (no relationship to its table) shows the whole
    // measure under every value
    if pairs.iter().all(|p| *p == (current, before)) {
        return Err("every value shows the whole measure: the field does not split it".into());
    }
    let sign = total.signum();
    let spread: f64 = pairs.iter().map(|(c, b)| (c - b).abs()).sum();
    if spread <= 0.0 {
        return Err("no value of the field changed".into());
    }
    let mut best = 0usize;
    let mut best_d = f64::NEG_INFINITY;
    for (i, (c, b)) in pairs.iter().enumerate() {
        let d = (c - b) * sign;
        if d > best_d {
            best_d = d;
            best = i;
        }
    }
    let (c, b) = pairs.get(best).copied().unwrap_or((0.0, 0.0));
    let score = (best_d.max(0.0) / spread).clamp(0.0, 1.0);
    Ok(Scored {
        field: name.to_string(),
        score,
        row: json!({
            "field": name,
            "score": round(score),
            "member": members.get(best).cloned().unwrap_or(Value::Null),
            "member_current": c,
            "member_previous": b,
            "member_change": c - b,
            "share_of_change": if total == 0.0 { Value::Null } else { json!(round((c - b) / total)) },
            "members": members.len(),
        }),
        pairable: None,
    })
}

/// The distribution score of a field: the total variation distance between its shares under
/// the point and the mean of its shares under each other point.
fn score_distribution(
    name: &str,
    members: &[Value],
    x0: &Value,
    others: &[Value],
    cell: &dyn Fn(&Value, &Value) -> f64,
) -> Result<Scored, String> {
    let shares = |x: &Value| -> Result<Option<Vec<f64>>, String> {
        let xs: Vec<f64> = members.iter().map(|m| cell(x, m)).collect();
        if xs.iter().any(|v| *v < 0.0) {
            return Err("negative values: shares are not defined".to_string());
        }
        let sum: f64 = xs.iter().sum();
        Ok((sum > 0.0).then(|| xs.iter().map(|v| v / sum).collect()))
    };
    let here = shares(x0)?.ok_or("the point's value is zero under this field")?;
    let mut mean = vec![0.0; members.len()];
    let mut count = 0usize;
    for x in others {
        if let Some(sh) = shares(x)? {
            for (m, v) in mean.iter_mut().zip(sh) {
                *m += v;
            }
            count += 1;
        }
    }
    if count == 0 {
        return Err("the other points have no value under this field".into());
    }
    for m in &mut mean {
        *m /= count as f64;
    }
    let score = (0.5 * here.iter().zip(&mean).map(|(a, b)| (a - b).abs()).sum::<f64>()).clamp(0.0, 1.0);
    let mut best = 0usize;
    let mut best_d = f64::NEG_INFINITY;
    for (i, (a, b)) in here.iter().zip(&mean).enumerate() {
        if a - b > best_d {
            best_d = a - b;
            best = i;
        }
    }
    Ok(Scored {
        field: name.to_string(),
        score,
        row: json!({
            "field": name,
            "score": round(score),
            "member": members.get(best).cloned().unwrap_or(Value::Null),
            "share_at_point": round(here.get(best).copied().unwrap_or(0.0)),
            "share_elsewhere": round(mean.get(best).copied().unwrap_or(0.0)),
            "members": members.len(),
        }),
        pairable: None,
    })
}

/// A score or a share to 4 decimals.
fn round(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last digits of a sum are those of the order its numbers were added in, which nobody chose.
    #[test]
    fn fields_that_explain_as_much_come_by_name() {
        let (one, other) = (0.1 + 0.2 + 0.3, 0.3 + 0.2 + 0.1);
        assert!(one != other);
        assert_eq!(better(one, other), Ordering::Equal);
        assert_eq!(better(one + 0.0001, other), Ordering::Greater);
        assert_eq!(better(-0.0, 0.0), Ordering::Equal);
    }
}
