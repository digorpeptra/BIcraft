//! The values of a chart's analysis lines (G309): the average, minimum, maximum, median and
//! percentile of a series, its least-squares trend and a scatter chart's ratio. The engine works
//! them out from every row of the result ([`of_rows`], `data.lines`), the renderer draws those,
//! and falls back to the points it holds ([`Values`], [`fit`]) for data that has none.
//!
//! The points are the ones the chart draws (`data::chart_data`): a category's rows added up, the
//! first value column split by the legend, a small multiple's rows on their own, the categories
//! outside a continuous axis' start and end left out.
//!
//! Role: evaluate value statistics

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use crate::data::{Rc, arr, date_bound, fin, get, key_of, role_class, sk};

/// Most legend values with lines: the series a chart draws.
const MAX_LEGEND: usize = 60;
/// Most value columns with lines.
const MAX_COLUMNS: usize = 20;
/// Most entries of `data.lines` (a small multiple, legend value and value column each).
const MAX_ENTRIES: usize = 20_000;
/// Most lines of one visual read.
const MAX_LINES: usize = 500;
/// Largest value a point holds, as `data::chart_data` bounds it.
const MAX_VALUE: f64 = 1e15;

// --- arithmetic ------------------------------------------------------------------------------

/// A series' values, sorted.
pub(crate) struct Values(Vec<f64>);

impl Values {
    /// `None` without values.
    pub(crate) fn of(mut xs: Vec<f64>) -> Option<Values> {
        xs.sort_unstable_by(f64::total_cmp);
        (!xs.is_empty()).then_some(Values(xs))
    }

    /// The value at the fraction `p` of the sorted values, between the two nearest.
    fn quantile(&self, p: f64) -> f64 {
        let k = p.clamp(0.0, 1.0) * self.0.len().saturating_sub(1) as f64;
        let i = k.floor() as usize;
        let a = self.0.get(i).copied().unwrap_or(0.0);
        let b = self.0.get(i.saturating_add(1)).copied().unwrap_or(a);
        a + (b - a) * (k - i as f64)
    }

    /// The value of a line of kind `kind` (`percentile`: 0 to 100);
    /// `None` for another kind.
    pub(crate) fn line(&self, kind: &str, percentile: f64) -> Option<f64> {
        Some(match kind {
            "average" => self.0.iter().sum::<f64>() / self.0.len() as f64,
            "min" => *self.0.first()?,
            "max" => *self.0.last()?,
            "median" => self.quantile(0.5),
            "percentile" => self.quantile(percentile / 100.0),
            _ => return None,
        })
    }
}

/// A least-squares line: `value` at `at`, `slope` for each unit after it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trend {
    pub at: f64,
    pub value: f64,
    pub slope: f64,
}

impl Trend {
    /// The line's value at 0.
    pub(crate) fn origin(&self) -> f64 {
        self.value - self.slope * self.at
    }
}

/// The least-squares line of `points`, measured from `at` so that dates keep their precision;
/// `None` under two different places.
pub(crate) fn fit(points: impl Iterator<Item = (f64, f64)>, at: f64) -> Option<Trend> {
    let (mut k, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (x, y) in points {
        let x = x - at;
        k += 1.0;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    let d = k * sxx - sx * sx;
    if k < 2.0 || d == 0.0 {
        return None;
    }
    let slope = (k * sxy - sx * sy) / d;
    let value = (sy - slope * sx) / k;
    (slope.is_finite() && value.is_finite() && at.is_finite()).then_some(Trend { at, value, slope })
}

// --- from every row --------------------------------------------------------------------------

/// A cell of the result, as its JSON tells it apart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cell<'a> {
    Blank,
    Num(f64),
    /// A date and time: microseconds since serial 0 (1899-12-30).
    Date(i64),
    Text(&'a str),
    Bool(bool),
}

/// What tells a category, a legend value or a small multiple apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Id<'a> {
    Blank,
    Num(u64),
    Date(i64),
    Text(&'a str),
    Bool(bool),
}

impl<'a> Cell<'a> {
    pub(crate) fn id(self) -> Id<'a> {
        match self {
            Cell::Blank => Id::Blank,
            // 0 and -0 are one value
            Cell::Num(x) => Id::Num(if x == 0.0 { 0.0f64 } else { x }.to_bits()),
            Cell::Date(s) => Id::Date(s),
            Cell::Text(t) => Id::Text(t),
            Cell::Bool(b) => Id::Bool(b),
        }
    }

    /// Its place on a continuous axis: a number, or a date as an OLE serial (days).
    fn place(self) -> Option<f64> {
        match self {
            Cell::Num(x) => Some(x).filter(|x| x.is_finite() && x.abs() < MAX_VALUE),
            Cell::Date(s) => Some(s as f64 / 86_400_000_000.0),
            _ => None,
        }
    }

    fn number(self) -> Option<f64> {
        match self {
            // (a line through an infinite value has no place, and is not that of the others)
            Cell::Num(x) => Some(x).filter(|x| !x.is_nan()),
            _ => None,
        }
    }
}

/// A result's rows, in the visual's order.
pub trait Rows {
    /// How many rows there are.
    fn count(&self) -> usize;
    /// The cell of row `row` in data column `column`.
    fn cell(&self, row: usize, column: usize) -> Cell<'_>;
    /// The same cell as the data gives it.
    fn value(&self, row: usize, column: usize) -> Value;
}

/// The analysis lines of a visual that read its values, and the settings that decide which
/// values they read.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// Each statistical line: its kind, the data column it follows, its percentile.
    stats: Vec<(String, Option<usize>, f64)>,
    trend: bool,
    ratio: bool,
    /// The data column that splits the visual into small multiples.
    panel: Option<usize>,
    /// `format.x_axis`.
    axis: Value,
}

impl Asked {
    /// Those of a visual's `format` (`reference_lines`, `x_axis`, `small_multiples`); `None`
    /// when no line reads the values.
    pub fn of(format: &Value) -> Option<Asked> {
        let mut a = Asked::default();
        for l in arr(get(format, "reference_lines")).iter().take(MAX_LINES) {
            match sk(l, "kind") {
                kind @ ("average" | "min" | "max" | "median" | "percentile") => a.stats.push((
                    kind.to_string(),
                    index(get(l, "column")),
                    fin(get(l, "percentile")).unwrap_or(50.0),
                )),
                "trend" => a.trend = true,
                "ratio_line" => a.ratio = true,
                _ => {}
            }
        }
        if a.stats.is_empty() && !a.trend && !a.ratio {
            return None;
        }
        a.panel = index(get(get(format, "small_multiples"), "column"));
        a.axis = get(format, "x_axis").clone();
        Some(a)
    }

    /// The kinds of the lines that read data columns `read` (a trend reads every value).
    pub fn kinds_of(&self, read: &[usize]) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for k in ["average", "min", "max", "median", "percentile"] {
            if self
                .stats
                .iter()
                .any(|(kind, c, _)| kind == k && c.is_some_and(|c| read.contains(&c)))
            {
                out.push(k);
            }
        }
        if self.trend && !read.is_empty() {
            out.push("trend");
        }
        if self.ratio && !read.is_empty() {
            out.push("ratio_line");
        }
        out
    }

    /// The ends of a continuous axis over a category column (`date`: of dates), when it has any.
    fn range(&self, date: bool) -> Option<(f64, f64)> {
        if sk(&self.axis, "axis_type")
            .trim_matches('\'')
            .eq_ignore_ascii_case("categorical")
        {
            return None;
        }
        let end = |k: &str| match date {
            true => date_bound(get(&self.axis, k)),
            false => fin(get(&self.axis, k)),
        };
        match (end("min"), end("max")) {
            (None, None) => None,
            (Some(a), Some(b)) if a >= b => None,
            (a, b) => Some((a.unwrap_or(f64::NEG_INFINITY), b.unwrap_or(f64::INFINITY))),
        }
    }
}

fn index(x: &Value) -> Option<usize> {
    x.as_u64().and_then(|n| usize::try_from(n).ok())
}

/// A value column: its index, whether it is on the secondary axis.
#[derive(Clone, Copy)]
struct ValueColumn {
    at: usize,
    y2: bool,
}

/// `data.lines` of a chart whose result has `columns` and `rows`: `[{column, panel?, legend?,
/// average?, min?, max?, median?, percentiles?: [[percentile, value]], trend?: {axis?, order?},
/// ratio?, clipped?}]`, one entry per small multiple, legend value and value column the lines can
/// follow. `trend.axis` is fitted against the axis' values, `trend.order` against the
/// categories' order; `clipped`: the categories outside the axis' ends are left out. `leave`:
/// the data columns whose values are not final yet. `None` when there is nothing to give.
pub fn of_rows<R: Rows>(asked: &Asked, columns: &[Value], leave: &[usize], rows: &R) -> Option<Value> {
    let mut cats = Vec::new();
    let mut legend = None;
    let mut values = Vec::new();
    let (mut sx, mut sy) = (None, None);
    for (i, c) in columns.iter().enumerate() {
        // a hidden field (a visual calculation's input) is not drawn
        if Some(i) == asked.panel || get(c, "hidden") == &Value::Bool(true) {
            continue;
        }
        let role = sk(c, "role");
        if role.eq_ignore_ascii_case("x") {
            sx = sx.or(Some(i));
        } else if role.eq_ignore_ascii_case("y") {
            sy = sy.or(Some(i));
        }
        match role_class(role) {
            Rc::Cat => cats.push(i),
            Rc::Leg => legend = legend.or(Some(i)),
            rc @ (Rc::Val | Rc::Y2 | Rc::None) => values.push(ValueColumn {
                at: i,
                y2: rc == Rc::Y2,
            }),
            _ => {}
        }
    }
    // the first category column and up to three levels under it
    cats.truncate(4);
    let date = cats.first().and_then(|c| columns.get(*c)).is_some_and(|c| {
        let t = sk(c, "data_type").to_lowercase();
        t.contains("date") || t.contains("time")
    });
    // the small multiples, each with its rows; without them every row
    let mut panels: Vec<(Option<Value>, Option<Vec<u32>>)> = Vec::new();
    match asked.panel {
        None => panels.push((None, None)),
        Some(p) => {
            let mut at: HashMap<Id<'_>, usize> = HashMap::new();
            for r in 0..rows.count() {
                let k = *at.entry(rows.cell(r, p).id()).or_insert_with(|| {
                    panels.push((Some(rows.value(r, p)), Some(Vec::new())));
                    panels.len().saturating_sub(1)
                });
                if let (Some((_, Some(list))), Ok(r)) = (panels.get_mut(k), u32::try_from(r)) {
                    list.push(r);
                }
            }
        }
    }
    let mut out: Vec<Value> = Vec::new();
    for (value, list) in &panels {
        let chart = Chart {
            asked,
            rows,
            list: list.as_deref(),
        };
        let entries = match (sx, sy) {
            (Some(x), Some(y)) => chart.scatter(x, y),
            _ if cats.is_empty() => Vec::new(),
            _ => chart.entries(&cats, legend, &values, leave, date),
        };
        for mut e in entries {
            if out.len() >= MAX_ENTRIES {
                break;
            }
            if let Some(v) = value {
                e.insert("panel".into(), v.clone());
            }
            out.push(Value::Object(e));
        }
    }
    (!out.is_empty()).then_some(Value::Array(out))
}

/// Whether `lines`, made by [`of_rows`], may lack those of the last small multiples.
pub fn is_cut(lines: &Value) -> bool {
    arr(lines).len() >= MAX_ENTRIES
}

/// One chart: every row, or a small multiple's.
struct Chart<'r, R> {
    asked: &'r Asked,
    rows: &'r R,
    list: Option<&'r [u32]>,
}

/// The categories of a chart's rows.
struct Categories {
    /// Each row's category, numbered in order of first appearance.
    of: Vec<u32>,
    /// Each category's place on a continuous axis; `None` when one has none.
    places: Option<Vec<f64>>,
}

impl<R: Rows> Chart<'_, R> {
    fn len(&self) -> usize {
        self.list.map_or_else(|| self.rows.count(), <[u32]>::len)
    }

    /// The result's row of the chart's `k`-th.
    fn row(&self, k: usize) -> usize {
        match self.list {
            None => k,
            Some(l) => l.get(k).map_or(usize::MAX, |r| *r as usize),
        }
    }

    fn categories(&self, cats: &[usize]) -> Categories {
        let n = self.len();
        if let [c] = cats {
            // values that go one way, as a sorted axis gives them: a new value is a new category
            let mut of = Vec::with_capacity(n);
            let mut places: Vec<f64> = Vec::new();
            let mut up = None;
            for k in 0..n {
                let Some(x) = self.rows.cell(self.row(k), *c).place() else {
                    break;
                };
                match places.last() {
                    Some(last) if *last == x => {}
                    Some(last) if *up.get_or_insert(x > *last) != (x > *last) => break,
                    _ => places.push(x),
                }
                of.push(u32::try_from(places.len().saturating_sub(1)).unwrap_or(u32::MAX));
            }
            if of.len() == n {
                return Categories {
                    of,
                    places: Some(places),
                };
            }
        }
        let mut at: HashMap<[Id<'_>; 4], u32> = HashMap::new();
        let mut places = (cats.len() == 1).then(Vec::new);
        let mut of = Vec::with_capacity(n);
        for k in 0..n {
            let mut key = [Id::Blank; 4];
            for (slot, c) in key.iter_mut().zip(cats) {
                *slot = self.rows.cell(self.row(k), *c).id();
            }
            let next = u32::try_from(at.len()).unwrap_or(u32::MAX);
            of.push(*at.entry(key).or_insert_with(|| {
                let place = cats.first().and_then(|c| self.rows.cell(self.row(k), *c).place());
                match (&mut places, place) {
                    (Some(p), Some(x)) => p.push(x),
                    _ => places = None,
                }
                next
            }));
        }
        Categories { of, places }
    }

    /// The entries of a chart over categories.
    fn entries(
        &self,
        cats: &[usize],
        legend: Option<usize>,
        values: &[ValueColumn],
        leave: &[usize],
        date: bool,
    ) -> Vec<Map<String, Value>> {
        let c = self.categories(cats);
        let ends = match &c.places {
            Some(p) if p.len() > 1 => self.asked.range(date),
            _ => None,
        };
        let left = |v: &&ValueColumn| !v.y2;
        // a legend splits the first value column into series
        let split = legend.and_then(|l| Some((l, values.iter().find(left)?.at)));
        let mut out = Vec::new();
        if let Some((l, v)) = split.filter(|(_, v)| !leave.contains(v)) {
            let mut at: HashMap<Id<'_>, usize> = HashMap::new();
            let mut ids: Vec<Id<'_>> = Vec::new();
            let mut series: Vec<(Value, Vec<(u32, f64)>)> = Vec::new();
            let mut next = 0usize;
            for (k, cat) in c.of.iter().enumerate() {
                let r = self.row(k);
                let id = self.rows.cell(r, l).id();
                // a category's rows give the legend's values in the same order: the one after the
                // last is tried first
                let s = if ids.get(next) == Some(&id) {
                    next
                } else {
                    match at.get(&id) {
                        Some(s) => *s,
                        None if series.len() >= MAX_LEGEND => continue,
                        None => {
                            at.insert(id, series.len());
                            ids.push(id);
                            series.push((self.rows.value(r, l), Vec::new()));
                            series.len().saturating_sub(1)
                        }
                    }
                };
                next = if s.saturating_add(1) < ids.len() {
                    s.saturating_add(1)
                } else {
                    0
                };
                if let (Some(y), Some(s)) = (self.rows.cell(r, v).number(), series.get_mut(s)) {
                    s.1.push((*cat, y));
                }
            }
            for (value, points) in series {
                if let Some(mut e) = self.entry(by_category(points), &c, ends, None) {
                    e.insert("column".into(), json!(v));
                    e.insert("legend".into(), value);
                    out.push(e);
                }
            }
        }
        if split.is_some() {
            return out;
        }
        // the value columns, each a series: those the lines follow, every one for a trend, and the
        // first, which a line of a column not drawn on its axis follows
        let mut first = true;
        for v in values.iter().take(MAX_COLUMNS) {
            let followed = self.asked.stats.iter().any(|(_, col, _)| *col == Some(v.at));
            if leave.contains(&v.at) || !(first || followed || self.asked.trend) {
                continue;
            }
            let points: Vec<(u32, f64)> =
                c.of.iter()
                    .enumerate()
                    .filter_map(|(k, cat)| Some((*cat, self.rows.cell(self.row(k), v.at).number()?)))
                    .collect();
            let points = by_category(points);
            let col = (!first).then_some(v.at);
            if let Some(mut e) = self.entry(points, &c, ends, col) {
                first = false;
                e.insert("column".into(), json!(v.at));
                out.push(e);
            }
        }
        out
    }

    /// The lines of the series of `points`, one a category: every line's, or those that follow
    /// data column `only`.
    fn entry(
        &self,
        mut points: Vec<(u32, f64)>,
        c: &Categories,
        ends: Option<(f64, f64)>,
        only: Option<usize>,
    ) -> Option<Map<String, Value>> {
        let place = |cat: u32| c.places.as_ref().and_then(|p| p.get(cat as usize)).copied();
        if let Some((a, b)) = ends {
            points.retain(|(cat, _)| place(*cat).is_some_and(|x| x >= a - 1e-9 && x <= b + 1e-9));
        }
        let mut e = Map::new();
        if self.asked.trend {
            let mut t = Map::new();
            // from the first place a point has
            let at = points
                .iter()
                .filter_map(|(cat, _)| place(*cat))
                .fold(f64::INFINITY, f64::min);
            let on_axis = points.iter().filter_map(|(cat, y)| Some((place(*cat)?, *y)));
            if let Some(f) = fit(on_axis, at) {
                t.insert("axis".into(), trend_json(f));
            }
            if ends.is_none()
                && let Some(f) = fit(points.iter().map(|(cat, y)| (f64::from(*cat), *y)), 0.0)
            {
                t.insert("order".into(), trend_json(f));
            }
            if !t.is_empty() {
                e.insert("trend".into(), Value::Object(t));
            }
        }
        self.stats(&mut e, points.into_iter().map(|p| p.1).collect(), &|col| {
            only.is_none_or(|o| col == Some(o))
        });
        if e.is_empty() {
            return None;
        }
        if ends.is_some() {
            e.insert("clipped".into(), json!(true));
        }
        Some(e)
    }

    /// Adds the statistical lines of values `xs` that follow a column `follows` accepts.
    fn stats(&self, e: &mut Map<String, Value>, xs: Vec<f64>, follows: &dyn Fn(Option<usize>) -> bool) {
        let asked: Vec<&(String, Option<usize>, f64)> =
            self.asked.stats.iter().filter(|s| follows(s.1)).collect();
        if asked.is_empty() {
            return;
        }
        let Some(xs) = Values::of(xs) else { return };
        let mut percentiles: Vec<Value> = Vec::new();
        for (kind, _, p) in asked {
            let Some(x) = xs.line(kind, *p).filter(|x| x.is_finite()) else {
                continue;
            };
            if kind == "percentile" {
                percentiles.push(json!([p, x]));
            } else {
                e.insert(kind.clone(), json!(x));
            }
        }
        if !percentiles.is_empty() {
            e.insert("percentiles".into(), Value::Array(percentiles));
        }
    }

    /// The entries of a scatter chart of `x` and `y`: the lines that follow `x`, then the others,
    /// the trend and the ratio.
    fn scatter(&self, x: usize, y: usize) -> Vec<Map<String, Value>> {
        let points: Vec<(f64, f64)> = (0..self.len())
            .filter_map(|k| {
                let r = self.row(k);
                Some((self.rows.cell(r, x).number()?, self.rows.cell(r, y).number()?))
            })
            .collect();
        let (mut ex, mut ey) = (Map::new(), Map::new());
        self.stats(&mut ex, points.iter().map(|p| p.0).collect(), &|c| c == Some(x));
        self.stats(&mut ey, points.iter().map(|p| p.1).collect(), &|c| c != Some(x));
        if self.asked.trend {
            let at = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
            if let Some(f) = fit(points.iter().copied(), at) {
                ey.insert("trend".into(), json!({"axis": trend_json(f)}));
            }
        }
        if self.asked.ratio
            && let Some(k) = ratio(points.iter().copied())
        {
            ey.insert("ratio".into(), json!(k));
        }
        [(x, ex), (y, ey)]
            .into_iter()
            .filter(|(_, e)| !e.is_empty())
            .map(|(c, mut e)| {
                e.insert("column".into(), json!(c));
                e
            })
            .collect()
    }
}

/// The slope of the line from the origin through the sums of `points`.
pub(crate) fn ratio(points: impl Iterator<Item = (f64, f64)>) -> Option<f64> {
    let (sx, sy) = points.fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    Some(sy / sx).filter(|k| sx != 0.0 && k.is_finite())
}

fn trend_json(t: Trend) -> Value {
    json!({"at": t.at, "value": t.value, "slope": t.slope})
}

/// One point a category, in the categories' order: its rows added up.
fn by_category(mut points: Vec<(u32, f64)>) -> Vec<(u32, f64)> {
    for p in &mut points {
        p.1 = p.1.clamp(-MAX_VALUE, MAX_VALUE);
    }
    if points.windows(2).all(|w| matches!(w, [a, b] if a.0 < b.0)) {
        return points;
    }
    points.sort_by_key(|p| p.0);
    let mut out: Vec<(u32, f64)> = Vec::with_capacity(points.len());
    for (cat, y) in points {
        match out.last_mut() {
            Some(last) if last.0 == cat => last.1 += y,
            _ => out.push((cat, y)),
        }
    }
    out
}

// --- read back -------------------------------------------------------------------------------

/// An entry of `data.lines`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lines {
    pub column: usize,
    /// The small multiple and the legend value it is about.
    pub panel: Option<Value>,
    pub legend: Option<Value>,
    /// Each statistical line's kind, percentile (0 but for a percentile) and value.
    stats: Vec<(&'static str, f64, f64)>,
    /// The trend against the axis' values, and against the categories' order.
    axis: Option<Trend>,
    order: Option<Trend>,
    pub(crate) ratio: Option<f64>,
    pub(crate) clipped: bool,
}

impl Lines {
    /// The same lines, of the whole visual and data column `column`.
    pub(crate) fn at_column(self, column: usize) -> Lines {
        Lines {
            column,
            panel: None,
            ..self
        }
    }

    /// The value of a line of kind `kind`.
    pub(crate) fn line(&self, kind: &str, percentile: f64) -> Option<f64> {
        let p = if kind == "percentile" { percentile } else { 0.0 };
        self.stats.iter().find(|s| s.0 == kind && s.1 == p).map(|s| s.2)
    }

    /// The trend against the axis' values (`axis`), else against the categories' order.
    pub(crate) fn trend(&self, axis: bool) -> Option<Trend> {
        if axis { self.axis } else { self.order }
    }

    /// Whether it is about the series of data column `j`, or of legend value `legend`.
    pub(crate) fn is_of(&self, j: Option<usize>, legend: Option<&Value>) -> bool {
        self.panel.is_none()
            && match (legend, &self.legend) {
                (Some(a), Some(b)) => key_of(a) == key_of(b),
                (None, None) => j == Some(self.column),
                _ => false,
            }
    }
}

/// `data.lines` of data `d`.
pub(crate) fn of_data(d: &Value) -> Vec<Lines> {
    let num = |x: &Value| fin(x).filter(|x| x.abs() <= 1e18);
    let trend = |t: &Value| {
        Some(Trend {
            at: num(get(t, "at"))?,
            value: num(get(t, "value"))?,
            slope: fin(get(t, "slope"))?,
        })
    };
    arr(get(d, "lines"))
        .iter()
        .take(MAX_ENTRIES)
        .filter_map(|e| {
            let mut stats: Vec<(&'static str, f64, f64)> = ["average", "min", "max", "median"]
                .into_iter()
                .filter_map(|k| Some((k, 0.0, num(get(e, k))?)))
                .collect();
            stats.extend(
                arr(get(e, "percentiles"))
                    .iter()
                    .take(MAX_LINES)
                    .filter_map(|p| match arr(p) {
                        [p, x] => Some(("percentile", num(p)?, num(x)?)),
                        _ => None,
                    }),
            );
            Some(Lines {
                column: index(get(e, "column"))?,
                panel: e.get("panel").cloned(),
                legend: e.get("legend").cloned(),
                stats,
                axis: trend(get(get(e, "trend"), "axis")),
                order: trend(get(get(e, "trend"), "order")),
                ratio: num(get(e, "ratio")),
                clipped: get(e, "clipped") == &Value::Bool(true),
            })
        })
        .collect()
}
