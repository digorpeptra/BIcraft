//! The visuals of a page in words: each one's values as a table of texts, its columns named and its
//! cells formatted as the renderer draws them. What a screen reader reads where the drawing is only
//! pixels (`docs/webui.md`, "Screen readers").
//! Role: format visual text accessibility

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::data::{Ctx, Dataset, arr, clip, dataset, get, sk};
use crate::fmt::fmt_cell;
use crate::fonts::FontBook;

/// Most characters of a cell.
const MAX_CELL: usize = 200;

/// A visual's values as texts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextTable {
    pub columns: Vec<String>,
    /// The rows asked for, at most their number: the first ones, or those from [`Window::from`].
    pub rows: Vec<Vec<String>>,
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
        let v = other.as_ref().unwrap_or(v);
        let ds = dataset(v, &ctx);
        if ds.cols.is_empty() {
            continue;
        }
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
            },
        );
    }
    out
}
