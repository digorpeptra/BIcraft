//! What a chart draws for a wider group than its rows: the line of a combo chart beside a legend (its axis alone),
//! the number in a donut (the whole visual), the column of a waterfall with a breakdown (its category). Power BI
//! Desktop 2.161.851.0 asks for that value without the legend, the slices or the breakdown, under the same filters;
//! the rows add up to it for a sum only, not for a distinct count, an average or a ratio (G1170).
//!
//! `data.subtotals` then has one level, as a matrix's: `{rows, columns: 0, data}`, `rows` the axis' fields it
//! keeps, a row per member of these (and per small multiple) with a cell per visual field, null under the fields left out;
//! `error_bars` as `data.error_bars`, for its rows. Where the rows are known to add up, or the level could not be
//! computed ([`super::untotalled`] marks the columns then), there is none.
//! Role: evaluate visual measure

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};

use bicraft_report::{FieldRef, Visual};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};
use serde_json::{Map, Value, json};

use super::every::Dress;
use super::{
    Ctx, Fail, Grid, Item, Out, Query, Total, add_extra, columns, format, general, grid, matrix, out_json,
    same_field,
};
use crate::Session;
use crate::visual_extras::ErrorBars;

/// The charts that draw lines of their `Y2` values on the axis alone.
const LINES: [&str; 5] = [
    "lineStackedColumnComboChart",
    "lineClusteredColumnComboChart",
    "lineChart",
    "areaChart",
    "stackedAreaChart",
];

/// The charts that draw their columns by legend and lines of their `Y2` values on the axis alone.
const COMBOS: [&str; 2] = ["lineStackedColumnComboChart", "lineClusteredColumnComboChart"];

/// The key of a highlighted chart's data that has the values of its line beside a legend lit by the selection
/// ([`lit`]).
pub(crate) const LIT: &str = "line_highlights";

/// A wider group a chart draws.
pub(super) struct Wider {
    /// The grouping fields it keeps, by their place among the visual's.
    kept: Vec<usize>,
    /// The values drawn of it.
    drawn: Vec<usize>,
    /// The values asked, these among them.
    values: Vec<usize>,
}

fn is(role: &str, names: &[&str]) -> bool {
    names.iter().any(|n| role.eq_ignore_ascii_case(n))
}

/// The roles of the grouping fields that a chart like `v` leaves out of its wider group, and of the values it draws there.
fn roles(s: &Session, v: &Visual) -> Option<[&'static [&'static str]; 2]> {
    let ty = v.visual_type.as_deref()?;
    if is(ty, &LINES) {
        return Some([&["Series", "Legend"], &["Y2"]]);
    }
    if is(ty, &["waterfallChart"]) {
        return Some([&["Breakdown"], &["Y"]]);
    }
    // (the number is a Fluent 2 theme's)
    let theme = is(ty, &["donutChart"]).then(|| s.report.as_ref().and_then(crate::theme::resolve))??;
    let slices: &[&str] = &["Category", "Legend", "Series", "Details"];
    theme.fluent2.then_some([slices, &["Y"]])
}

/// The fields of `v` of one of the `roles` that group it, or that do not, by `is_group`.
fn having(v: &Visual, is_group: &[bool], roles: &[&str], group: bool) -> Vec<usize> {
    let grouped = |i: usize| is_group.get(i) == Some(&true);
    let fields = v.fields.iter().enumerate();
    let of = fields.filter(|(i, b)| grouped(*i) == group && is(&b.role, roles));
    of.map(|(i, _)| i).collect()
}

/// The columns that the wider group of `v` is grouped by, when it draws one: what a source is asked its distinct counts for
/// (`preview_dq_levels.rs`).
pub(super) fn columns_of<'v>(s: &Session, v: &'v Visual) -> Option<Vec<(&'v str, &'v str)>> {
    let is_group: Vec<bool> = v
        .fields
        .iter()
        .map(|b| matches!(b.field, FieldRef::Column { .. }))
        .collect();
    let [left, drawn] = roles(s, v)?;
    let gone = having(v, &is_group, left, true);
    if gone.is_empty() || having(v, &is_group, drawn, false).is_empty() {
        return None;
    }
    let kept = v.fields.iter().enumerate().filter(|(i, _)| !gone.contains(i));
    let columns = kept.filter_map(|(_, b)| match &b.field {
        FieldRef::Column { table, column } => Some((table.as_str(), column.as_str())),
        _ => None,
    });
    Some(columns.collect())
}

/// The grouping fields that the wider group of `v` keeps, when it leaves one out.
pub(super) fn kept(ctx: &Ctx<'_>, v: &Visual, is_group: &[bool]) -> Option<Vec<usize>> {
    let [left, _] = roles(ctx.s, v)?;
    let gone = having(v, is_group, left, true);
    let grouped = |i: &usize| is_group.get(*i) == Some(&true) && !gone.contains(i);
    (!gone.is_empty()).then(|| (0..v.fields.len()).filter(grouped).collect())
}

/// Leaves out of `grid`, the rows of `v`, those that have a value for the line of a combo chart with a legend and none
/// for its columns: Power BI Desktop 2.161.851.0 joins the line to the rows of the columns, so a category without
/// a column is not on the axis (G1180). Gives the members of the wider group of the rows left out, whose line may be
/// asked. `calculated`: the roles of its visual calculations, computed later.
pub(super) fn without_columns(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    grid: &mut Grid,
    calculated: &[&str],
) -> HashSet<String> {
    let mut left = HashSet::new();
    let Some(columns) = columns_beside(v, &grid.is_group, calculated) else {
        return left;
    };
    let kept = kept(ctx, v, &grid.is_group).unwrap_or_default();
    let mut gone = |blank: bool, cell: &dyn Fn(usize) -> Out| {
        if blank {
            left.insert(member(&kept, &|i| out_json(&cell(i)).to_string()));
        }
        !blank
    };
    let held = match &mut ctx.st.as_columns {
        columns::AsColumns::Made(made) => {
            let blank = |r: usize| columns.iter().all(|c| matches!(made.out(r, *c), Out::Blank));
            let keep: Vec<bool> = (0..made.len())
                .map(|r| gone(blank(r), &|i| made.out(r, i)))
                .collect();
            made.keep(&keep);
            keep.len()
        }
        _ => {
            let held = grid.rows.len();
            grid.rows.retain(|r| {
                let at = |i: usize| r.get(i).cloned().unwrap_or(Out::Blank);
                gone(columns.iter().all(|c| matches!(at(*c), Out::Blank)), &at)
            });
            held
        }
    };
    if left.is_empty() {
        return left;
    }
    let now = match &ctx.st.as_columns {
        columns::AsColumns::Made(made) => made.len(),
        _ => grid.rows.len(),
    };
    if let Total::Counted(n) | Total::Over(n) = &mut grid.total {
        *n = n.saturating_sub(held.saturating_sub(now));
    }
    left
}

/// The places of the values that the combo chart `v` draws as columns, when it has a legend and a line beside them.
fn columns_beside(v: &Visual, is_group: &[bool], calculated: &[&str]) -> Option<Vec<usize>> {
    let combo = v.visual_type.as_deref().is_some_and(|t| is(t, &COMBOS));
    let legend = !having(v, is_group, &["Series", "Legend"], true).is_empty();
    if !combo || !legend || calculated.iter().any(|r| is(r, &["Y"])) {
        return None;
    }
    let columns = having(v, is_group, &["Y"], false);
    (!columns.is_empty() && !having(v, is_group, &["Y2"], false).is_empty()).then_some(columns)
}

/// Whether the rows of `v` are cut by [`without_columns`]: every one is read.
pub(super) fn is_cut(v: &Visual) -> bool {
    let is_group: Vec<bool> = v
        .fields
        .iter()
        .map(|b| matches!(b.field, FieldRef::Column { .. }))
        .collect();
    columns_beside(v, &is_group, &[]).is_some()
}

/// The values of the line of a chart with a legend that a selection in another visual lights up: a row for each
/// category (and small multiple) of its data `d`, a cell per column, null but under its members and its `Y2` values; from
/// `h`, its data under the selection, whose own rows or wider level have them (Power BI Desktop 2.161.851.0 draws the
/// line again through these values, G1180). `None` where no line is drawn for the axis alone.
pub(crate) fn lit(d: &Value, h: &Value, keys: &TextStorage) -> Option<Result<Value, String>> {
    let list = |o: &'_ Value, k: &str| o.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let columns = list(d, "columns");
    let has = |c: &Value, group: bool, names: &[&str]| {
        let of = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default();
        (of("kind") == "column") == group && (names.is_empty() || is(of("role"), names))
    };
    let at = |group: bool, names: &[&str]| -> Vec<usize> {
        let of = columns.iter().enumerate();
        of.filter(|(_, c)| has(c, group, names)).map(|(i, _)| i).collect()
    };
    let (legend, lines) = (at(true, &["Series", "Legend"]), at(false, &["Y2"]));
    if legend.is_empty() || lines.is_empty() || at(false, &["Y"]).is_empty() {
        return None;
    }
    let kept: Vec<usize> = at(true, &[])
        .into_iter()
        .filter(|i| !legend.contains(i))
        .collect();
    let key = |r: &Value| -> Vec<Result<EquivalenceKey, String>> {
        let cell = |i: &usize| match r.get(*i) {
            Some(Value::String(t)) => Ok(keys.equivalence_key(t)),
            Some(x) => Err(x.to_string()),
            None => Err("null".into()),
        };
        kept.iter().map(cell).collect()
    };
    let level = h.get("subtotals").and_then(|l| l.get(0)?.get("data")?.as_array());
    let missing = |i: &usize| h.pointer(&format!("/columns/{i}/{}", super::untotalled::TOTAL_MISSING));
    if level.is_none() && lines.iter().any(|i| missing(i).is_some()) {
        let why = h.get("subtotals_reason").and_then(Value::as_str);
        return Some(Err(why
            .unwrap_or("the values of the line were not computed")
            .to_string()));
    }
    // (without a level of their own the rows add up to it)
    let rows = level.or_else(|| h.get("rows")?.as_array());
    let mut lit: HashMap<_, Vec<Value>> = HashMap::new();
    for r in rows.into_iter().flatten() {
        let sums = lit
            .entry(key(r))
            .or_insert_with(|| vec![Value::Null; lines.len()]);
        for (sum, i) in sums.iter_mut().zip(&lines) {
            *sum = plus(sum, r.get(*i).unwrap_or(&Value::Null));
        }
    }
    let mut met = HashSet::new();
    let mut out = Vec::new();
    for r in d.get("rows").and_then(Value::as_array).into_iter().flatten() {
        let k = key(r);
        if !met.insert(member(&kept, &|i| r.get(i).unwrap_or(&Value::Null).to_string())) {
            continue;
        }
        let mut row = vec![Value::Null; columns.len()];
        for i in &kept {
            if let (Some(to), Some(x)) = (row.get_mut(*i), r.get(*i)) {
                *to = x.clone();
            }
        }
        for (i, x) in lines.iter().zip(lit.get(&k).into_iter().flatten()) {
            if let Some(to) = row.get_mut(*i) {
                *to = x.clone();
            }
        }
        out.push(Value::Array(row));
    }
    Some(Ok(Value::Array(out)))
}

/// `a` and `b` added up: the other one where one is blank.
fn plus(a: &Value, b: &Value) -> Value {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64())
        && let Some(sum) = x.checked_add(y)
    {
        return json!(sum);
    }
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => json!(x + y),
        (Some(_), None) => a.clone(),
        _ => b.clone(),
    }
}

/// The wider group that `v`, whose grouping fields are `is_group`, draws; `calculated`: the roles of its visual
/// calculations, which are not among its fields.
pub(super) fn of(ctx: &Ctx<'_>, v: &Visual, is_group: &[bool], calculated: &[&str]) -> Option<Wider> {
    let [_, drawn] = roles(ctx.s, v)?;
    let kept = kept(ctx, v, is_group)?;
    let by_calculation = calculated.iter().any(|r| is(r, drawn));
    let drawn = having(v, is_group, drawn, false);
    let mut values = drawn.clone();
    if values.is_empty() && !by_calculation {
        return None;
    }
    // a calculation may read any value; and the format of the whole visual's is that of its total
    if !calculated.is_empty() || kept.is_empty() {
        let value = |i: &usize| is_group.get(*i) != Some(&true);
        values = (0..v.fields.len()).filter(value).collect();
    }
    Some(Wider { kept, drawn, values })
}

impl Wider {
    /// How many fields of the axis it keeps: its level, as `data.subtotals` counts them.
    pub(super) fn rows(&self, v: &Visual) -> usize {
        let split = |i: &&usize| v.fields.get(**i).is_some_and(|b| is(&b.role, &["SmallMultiple"]));
        self.kept.iter().filter(|i| !split(i)).count()
    }

    /// Whether `v` has nothing to draw without it.
    pub(super) fn is_all_drawn(&self, v: &Visual) -> bool {
        v.visual_type
            .as_deref()
            .is_some_and(|t| is(t, &["waterfallChart"]))
    }

    /// Whether the rows of the data `o` add up to it, to what is drawn of it: all there, every value a sum or a count
    /// of rows that no two groups share. (The renderer takes the mean of percentages.)
    pub(super) fn adds_up(
        &self,
        ctx: &mut Ctx<'_>,
        v: &Visual,
        bars: &[ErrorBars],
        o: &Map<String, Value>,
        part: bool,
    ) -> bool {
        // (`part`: rows were left out, of its first ones or of those without a column)
        if part || o.get("truncated").and_then(Value::as_bool) != Some(false) {
            return false;
        }
        let shown = o.get("columns").and_then(Value::as_array);
        let percent = |i: &usize| {
            let Some(b) = v.fields.get(*i) else { return true };
            let own = shown.and_then(|c| c.get(*i)?.get("format_string")?.as_str());
            let text = own.or_else(|| match &b.field {
                FieldRef::Measure { table, measure } => super::model_table(ctx.model, table)
                    .and_then(|t| t.measures.iter().find(|m| m.name.same_name(measure)))
                    .and_then(|m| m.format_string.as_deref()),
                FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
                    super::model_table(ctx.model, table)
                        .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
                        .and_then(|c| c.format_string.as_deref())
                }
                FieldRef::Other { .. } => None,
            });
            b.show_as.is_some()
                || text.is_some_and(|f| f.contains('%') || f.trim().eq_ignore_ascii_case("percent"))
        };
        if self.drawn.iter().any(percent) {
            return false;
        }
        let mut fields: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).collect();
        let mut read = self.drawn.clone();
        for f in self.bounds(bars) {
            read.push(fields.len());
            fields.push(f);
        }
        let adding = general::adds::adding(ctx, &fields);
        read.iter().all(|i| adding.get(*i) == Some(&true))
    }

    /// The fields of the bounds of the error bars of its values.
    fn bounds<'a>(&self, bars: &'a [ErrorBars]) -> impl Iterator<Item = &'a FieldRef> {
        let of: Vec<usize> = self.drawn.clone();
        bars.iter()
            .filter(move |b| of.contains(&b.series))
            .flat_map(|b| b.upper.iter().chain(&b.lower))
    }

    /// Its level of `data.subtotals`, asked under the visual's outer `filters`: the members that the data `o` has rows of,
    /// and those `left` out of them ([`without_columns`]: a part of their line may be lit), or every one when the rows are
    /// kept apart (`every`).
    pub(super) fn level(
        &self,
        ctx: &mut Ctx<'_>,
        v: &Visual,
        (is_group, filters): (&[bool], &[Item]),
        bars: &[ErrorBars],
        o: &Map<String, Value>,
        (every, left): (bool, &HashSet<String>),
    ) -> Result<Value, Fail> {
        let width = v.fields.len();
        let at: Vec<usize> = (0..width)
            .filter(|i| self.kept.contains(i) || (is_group.get(*i) != Some(&true) && self.values.contains(i)))
            .collect();
        let keep: Vec<bool> = (0..width).map(|i| at.contains(&i)).collect();
        let pv = matrix::with_fields(v, &keep);
        let mut extra: Vec<FieldRef> = Vec::new();
        for f in self.bounds(bars) {
            add_extra(&pv, &mut extra, f.clone());
        }
        let rows = if self.kept.is_empty() {
            let mut asked: Vec<FieldRef> = pv.fields.iter().map(|b| b.field.clone()).collect();
            asked.extend(extra.iter().cloned());
            vec![general::values_in(ctx, &asked, filters)?]
        } else {
            let q = Query {
                filters,
                extra: &extra,
                conditions: false,
                counted: 0,
            };
            ctx.st.as_columns = columns::AsColumns::wanted(false);
            grid(ctx, &pv, &q)?.rows
        };
        let shown: Option<HashSet<String>> = (!every && !self.kept.is_empty()).then(|| {
            let rows = o.get("rows").and_then(Value::as_array);
            rows.into_iter()
                .flatten()
                .map(|r| member_of(r, &self.kept))
                .chain(left.iter().cloned())
                .collect()
        });
        // back to the visual's fields, the bounds after them
        let (mut data, mut wide) = (Vec::new(), Vec::new());
        for row in rows {
            let mut full = vec![Out::Blank; width.saturating_add(extra.len())];
            let to = at.iter().copied().chain(width..full.len());
            for (i, x) in to.zip(row) {
                if let Some(slot) = full.get_mut(i) {
                    *slot = x;
                }
            }
            let cells = Value::Array(full.iter().take(width).map(out_json).collect());
            if shown
                .as_ref()
                .is_none_or(|s| s.contains(&member_of(&cells, &self.kept)))
            {
                data.push(cells);
                wide.push(full);
            }
        }
        let mut level = Map::new();
        level.insert("rows".into(), json!(self.rows(v)));
        level.insert("columns".into(), json!(0));
        level.insert("data".into(), Value::Array(data));
        let all: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).chain(&extra).collect();
        let drawn: Vec<ErrorBars> = bars
            .iter()
            .filter(|b| self.drawn.contains(&b.series))
            .filter(|b| {
                let there = |f: &FieldRef| all.iter().any(|x| same_field(x, f));
                b.upper.iter().chain(&b.lower).all(there)
            })
            .cloned()
            .collect();
        if !drawn.is_empty() {
            let rules = format::Rules::default();
            let dress = Dress::of(&rules, &drawn, (&all, width), &wide, false);
            level.insert("error_bars".into(), Value::Array(dress.write(&wide).bars));
        }
        Ok(Value::Object(level))
    }
}

/// A chart's level of `data.subtotals`, its rows found by their members: what a window of the chart gives of it.
#[derive(Debug)]
pub(crate) struct Held {
    level: Value,
    kept: Vec<usize>,
    at: HashMap<String, usize>,
}

impl Held {
    /// The level that the data `d` of a chart has, taken out of it.
    pub(crate) fn taken(d: &mut Value) -> Option<Held> {
        let o = d.as_object_mut()?;
        let level = o.remove("subtotals")?.as_array_mut()?.pop()?;
        let mut left = vec!["Series", "Legend", "Breakdown"];
        if level.get("rows").and_then(Value::as_u64) == Some(0) {
            left.extend(["Category", "Details"]);
        }
        let of = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let columns = o.get("columns").and_then(Value::as_array).into_iter().flatten();
        let kept: Vec<usize> = columns
            .enumerate()
            .filter(|(_, c)| of(c, "kind") == "column" && !is(&of(c, "role"), &left))
            .map(|(i, _)| i)
            .collect();
        let rows = level.get("data").and_then(Value::as_array).into_iter().flatten();
        let at = rows.enumerate().map(|(i, r)| (member_of(r, &kept), i)).collect();
        Some(Held { level, kept, at })
    }

    /// The level, with the rows of the members that `rows` are of.
    pub(crate) fn of(&self, rows: &[Value]) -> Value {
        let mut met = HashSet::new();
        let at: Vec<usize> = rows
            .iter()
            .filter_map(|r| self.at.get(&member_of(r, &self.kept)).copied())
            .filter(|i| met.insert(*i))
            .collect();
        let pick = |a: &Value| -> Value {
            let of = |i: &usize| a.get(*i).cloned().unwrap_or(Value::Null);
            at.iter().map(of).collect()
        };
        let mut out = Map::new();
        for (k, x) in self.level.as_object().into_iter().flatten() {
            let x = match k.as_str() {
                "data" => pick(x),
                "error_bars" => {
                    let bars = x.as_array().into_iter().flatten().map(|b| {
                        let (upper, lower) = (b.get("upper"), b.get("lower"));
                        let bound = |a: Option<&Value>| a.map_or(Value::Null, pick);
                        json!({"column": b.get("column"), "upper": bound(upper), "lower": bound(lower)})
                    });
                    bars.collect()
                }
                _ => x.clone(),
            };
            out.insert(k.clone(), x);
        }
        Value::Object(out)
    }

    /// The first value drawn of each category, by the member at column `ci` of `columns`.
    pub(crate) fn values(&self, columns: &[Value], ci: usize) -> impl Fn(&Value) -> Option<f64> + use<> {
        let drawn = |c: &Value| {
            c.get("role")
                .and_then(Value::as_str)
                .is_some_and(|r| is(r, &["Y"]))
        };
        let vi = columns.iter().position(drawn).unwrap_or(usize::MAX);
        let rows = self.level.get("data").and_then(Value::as_array);
        let of = |r: &Value| Some((r.get(ci)?.to_string(), r.get(vi)?.as_f64()?));
        let by: HashMap<String, f64> = rows.into_iter().flatten().filter_map(of).collect();
        move |member| by.get(&member.to_string()).copied()
    }

    /// The bytes it holds in memory, estimated.
    pub(crate) fn size(&self) -> usize {
        let keys = self.at.keys().map(|k| k.len().saturating_add(48));
        crate::visual_rows::bytes(&self.level).saturating_add(keys.fold(0, usize::saturating_add))
    }
}

/// The members of row `r` at its columns `kept`, as one text.
fn member_of(r: &Value, kept: &[usize]) -> String {
    member(kept, &|i| r.get(i).unwrap_or(&Value::Null).to_string())
}

/// The members at the columns `kept`, each written by `cell`, as one text.
fn member(kept: &[usize], cell: &dyn Fn(usize) -> String) -> String {
    kept.iter().map(|i| cell(*i)).collect::<Vec<_>>().join("\u{1}")
}

#[cfg(test)]
#[path = "preview_wider_tests.rs"]
mod tests;
