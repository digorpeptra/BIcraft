//! The visuals of a page in words: each one's values as a table of texts, its columns named and its
//! cells formatted as the renderer draws them. What a screen reader reads where the drawing is only
//! pixels (`docs/webui.md`, "Screen readers").
//! Role: format visual text accessibility

use std::collections::HashMap;

use serde_json::Value;

use crate::data::{Ctx, arr, clip, dataset, get, sk};
use crate::fmt::fmt_cell;
use crate::fonts::FontBook;

/// Most characters of a cell.
const MAX_CELL: usize = 200;

/// A visual's values as texts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextTable {
    pub columns: Vec<String>,
    /// The first rows of the result, at most the number asked for.
    pub rows: Vec<Vec<String>>,
    /// The rows of the whole result, more than `rows` when it was cut.
    pub total: usize,
    /// The result says only that it has more rows than it counted (`data.total_rows_over`):
    /// `total` is not their number.
    pub more: bool,
}

/// The values of the visuals of page `page` of `snap` that have some, by visual name, at most
/// `max_rows` rows each (`culture` as `RenderOptions::culture`). An image column or a sparkline
/// has a name and empty cells.
pub fn text_tables(
    snap: &Value,
    page: usize,
    fonts: &FontBook,
    culture: Option<&str>,
    max_rows: usize,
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
        let ds = dataset(v, crate::render_kind(sk(v, "type")).unwrap_or("other"), &ctx);
        if ds.fake || ds.cols.is_empty() {
            continue;
        }
        let cell = |x: &Value, i: usize| match ds.cols.get(i) {
            Some(c) if !c.image && c.spark.is_none() => {
                clip(&fmt_cell(x, Some(&c.cf()), &ctx.loc, false), MAX_CELL)
            }
            _ => String::new(),
        };
        let rows: Vec<Vec<String>> = ds
            .rows
            .iter()
            .take(max_rows)
            .map(|r| r.iter().enumerate().map(|(i, x)| cell(x, i)).collect())
            .collect();
        out.insert(
            sk(v, "name").to_string(),
            TextTable {
                columns: ds.cols.iter().map(|c| c.name.clone()).collect(),
                total: ds.total_rows.unwrap_or(0).max(ds.rows.len()),
                more: v.pointer("/data/total_rows").is_none_or(Value::is_null) && ds.total_rows.is_some(),
                rows,
            },
        );
    }
    out
}
