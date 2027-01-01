//! The visuals of a page in words: each one's values as a table of texts, its columns named and its
//! cells formatted as the renderer draws them. What a screen reader reads where the drawing is only
//! pixels (`docs/dev/interface.md`, "Screen readers in the browser").
//! Role: format visual text accessibility

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::data::{Ctx, Dataset, arr, clip, dataset, get, sk};
use crate::fmt::fmt_cell;
use crate::fonts::FontBook;
use crate::tables;

/// Most characters of a cell.
const MAX_CELL: usize = 200;

/// A visual's values as texts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextTable {
    pub columns: Vec<String>,
    /// The rows asked for, at most their number: the first ones, or those from [`Window::from`].
    pub rows: Vec<Vec<String>>,
    /// What is drawn under or beside the rows as their totals, a cell a column: a table's total row, the subtotals of
    /// a matrix for the members of `rows`, its grand total last. Not among the rows counted.
    pub totals: Vec<Vec<String>>,
    /// The place of the first of `rows` in the result.
    pub from: usize,
    /// The rows of the whole result, more than `rows` when it was cut.
    pub total: usize,
    /// The result says only that it has more rows than it counted (`data.total_rows_over`):
    /// `total` is not their number.
    pub more: bool,
    /// A slicer's items to pick from, those of `rows` (`None`: not a slicer of items).
    pub choices: Option<Choices>,
}

/// What a slicer of items offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    /// Only one item can be picked.
    pub single: bool,
    pub items: Vec<Choice>,
}

/// One item of a slicer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    /// The value `slicer_toggle` takes.
    pub value: Value,
    pub on: bool,
}

/// Where a visual's rows are read from, past its first ones.
#[derive(Debug, Clone, Default)]
pub struct Window {
    /// The place of the first row wanted in the result.
    pub from: usize,
    /// The rows read past the snapshot's (the `data` of `visual.rows`) and the place of the first;
    /// `None`: the snapshot's.
    pub data: Option<(usize, Arc<Value>)>,
}

/// The rows of `ds` as texts, at most `max` of them after the first `skip`. An image or a sparkline
/// is an empty text.
pub(crate) fn cells(ds: &Dataset, ctx: &Ctx<'_>, skip: usize, max: usize) -> Vec<Vec<String>> {
    let cell = |x: &Value, r: usize, i: usize| match ds.cols.get(i) {
        Some(c) if c.role == "events" && x.as_str().is_some_and(|t| t.contains('\t')) => clip(
            &crate::chart_pack::events::in_words(x.as_str().unwrap_or_default()),
            10 * MAX_CELL,
        ),
        Some(c) if !c.image && c.spark.is_none() => {
            clip(&fmt_cell(x, ds.cf(r, i).as_ref(), &ctx.loc, false), MAX_CELL)
        }
        _ => String::new(),
    };
    ds.rows
        .iter()
        .enumerate()
        .skip(skip)
        .take(max)
        .map(|(k, r)| r.iter().enumerate().map(|(i, x)| cell(x, k, i)).collect())
        .collect()
}

/// The totals visual `v` draws, for those of its rows after the first `skip`, at most `max` ([`TextTable::totals`]).
fn totals(v: &Value, ds: &Dataset, ctx: &Ctx<'_>, skip: usize, max: usize) -> Vec<Vec<String>> {
    let table = get(get(v, "format"), "table");
    let end = skip.saturating_add(max).min(ds.rows.len());
    let given = ds.rows.get(skip..end).unwrap_or_default();
    let shown = match sk(v, "type") {
        "tableEx" => {
            let row = tables::table_total(ds, table, ctx).unwrap_or_default();
            let texts: Vec<String> = row.into_iter().map(|c| clip(&c.t, MAX_CELL)).collect();
            return if texts.is_empty() { Vec::new() } else { vec![texts] };
        }
        "pivotTable" => tables::TotalsShown::of_table(table),
        _ if sk(get(v, "chart_pack"), "kind") == "matrix" => crate::chart_pack::matrix_totals_shown(v, ctx),
        _ => return Vec::new(),
    };
    let all = tables::matrix_totals(ds, &shown, given, ctx);
    let clipped = |r: Vec<String>| r.iter().map(|t| clip(t, MAX_CELL)).collect();
    all.into_iter().map(clipped).collect()
}

/// The figure visual `v` of `snap` shows, as it is written on the page: a card's, a new card's that has only
/// one, a KPI's indicator, the first of a multi-row card or of a BIcraft Card without a category, or the words
/// of a text box. `None`: another visual, or one without its data.
pub fn figure(snap: &Value, v: &Value, fonts: &FontBook, culture: Option<&str>) -> Option<String> {
    let ctx = Ctx::new(snap, fonts, culture);
    let ty = sk(v, "type");
    let text = if ty == "textbox" {
        crate::bodies::text_words(v, &ctx)
    } else {
        if sk(get(v, "data"), "status") != "ok" {
            return None;
        }
        let ds = dataset(v, &ctx);
        match ty {
            _ if sk(get(v, "chart_pack"), "kind") == "card" => crate::chart_pack::card_figure(v, &ds, &ctx)?,
            "kpi" => {
                let all = ds.total_rows.is_none_or(|n| n <= ds.rows.len());
                let f = crate::data::vis_format(v, "kpi", &ctx);
                // (its value is the last step's, which rows cut short do not have)
                all.then(|| crate::parts::kpi_figure(&ds, &f, &ctx)).flatten()?
            }
            "multiRowCard" => crate::bodies::multi_row_figure(&ds, &ctx)?,
            "card" => crate::bodies::card_figure(&ds, get(v, "format"), &ctx).1,
            "cardVisual" => crate::bodies::new_card_figure(&ds, get(v, "format"), &ctx)?,
            _ => return None,
        }
    };
    Some(clip(&text, MAX_CELL)).filter(|t| !t.is_empty())
}

/// The items a reader picks in slicer `v` of `snap`, at most `max` ([`Choices`]), and whether it has more
/// than those; of a slicer of several fields, the items of the first. `None`: a slicer of a range, of dates or
/// of a text, or one without its data.
pub fn slicer_items(
    snap: &Value,
    v: &Value,
    fonts: &FontBook,
    culture: Option<&str>,
    max: usize,
) -> Option<(Choices, bool)> {
    if sk(get(v, "data"), "status") != "ok" {
        return None;
    }
    let ctx = Ctx::new(snap, fonts, culture);
    let ds = dataset(v, &ctx);
    let (single, items) = crate::slicers::first_level(v, &ds, &ctx)?;
    let more = items.len() > max
        || ds.total_rows.is_some_and(|n| n > ds.rows.len())
        || get(get(v, "data"), "truncated").as_bool() == Some(true);
    let items = items
        .into_iter()
        .take(max)
        .map(|(value, label, on)| Choice {
            label: clip(&label, MAX_CELL),
            value,
            on,
        })
        .collect();
    Some((Choices { single, items }, more))
}

/// The values the slider of slicer `v` of `snap` goes through (a what-if parameter's, one at a time), in order,
/// and the one it is at. `None`: it is another slicer, or has no value.
pub fn slider_values(snap: &Value, v: &Value, fonts: &FontBook) -> Option<(Vec<Value>, Value)> {
    if sk(get(v, "data"), "status") != "ok" {
        return None;
    }
    let ctx = Ctx::new(snap, fonts, None);
    crate::slicers::slider_values(v, &dataset(v, &ctx), &ctx)
}

/// The values of the visuals of page `page` of `snap` that have some, by visual name, at most
/// `max_rows` rows each, from the first or from their `windows` (`culture` as `RenderOptions::culture`). An image column or a sparkline
/// has a name and empty cells.
pub fn text_tables(
    snap: &Value,
    page: usize,
    fonts: &FontBook,
    culture: Option<&str>,
    max_rows: usize,
    windows: &HashMap<String, Window>,
) -> HashMap<String, TextTable> {
    let ctx = Ctx::new(snap, fonts, culture);
    let visuals = snap
        .pointer(&format!("/report/pages/{page}/visuals"))
        .unwrap_or(&Value::Null);
    let mut out = HashMap::new();
    for v in arr(visuals).iter().take(2_000) {
        if sk(get(v, "data"), "status") != "ok" {
            continue;
        }
        let window = windows.get(sk(v, "name"));
        let from = window.map_or(0, |w| w.from);
        let read = window.and_then(|w| w.data.as_ref());
        // the rows held before the first wanted; a window that starts after it holds none of them
        let skip = read.map_or(Some(from), |(offset, _)| from.checked_sub(*offset));
        let other = read.map(|(_, data)| {
            let mut v = v.clone();
            v["data"] = Value::clone(data);
            v
        });
        // the total of a table is the snapshot's, whichever rows are read
        let whole = (other.is_some() && sk(v, "type") == "tableEx")
            .then(|| totals(v, &dataset(v, &ctx), &ctx, 0, max_rows));
        let v = other.as_ref().unwrap_or(v);
        let ds = dataset(v, &ctx);
        if ds.cols.is_empty() {
            continue;
        }
        let totals = whole.unwrap_or_else(|| totals(v, &ds, &ctx, skip.unwrap_or(usize::MAX), max_rows));
        let rows = cells(&ds, &ctx, skip.unwrap_or(usize::MAX), max_rows);
        out.insert(
            sk(v, "name").to_string(),
            TextTable {
                columns: ds.cols.iter().map(|c| c.name.clone()).collect(),
                from,
                total: ds.total_rows.unwrap_or(0).max(ds.rows.len()),
                choices: crate::slicers::choices(v, &ds, &ctx).map(|(single, items)| Choices {
                    single,
                    items: items
                        .into_iter()
                        .skip(skip.unwrap_or(usize::MAX))
                        .take(max_rows)
                        .map(|(value, label, on)| Choice {
                            label: clip(&label, MAX_CELL),
                            value,
                            on,
                        })
                        .collect(),
                }),
                more: v.pointer("/data/total_rows").is_none_or(Value::is_null) && ds.total_rows.is_some(),
                rows,
                totals,
            },
        );
    }
    out
}
