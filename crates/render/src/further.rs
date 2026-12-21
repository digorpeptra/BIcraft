//! Which visuals of a page read their rows past those the snapshot gives, and from where (#35):
//! the one rule the app's windows (`crates/ui/src/visual_rows.rs`) and the exports
//! (`report.render`, `report.export_pdf`) follow, so a visual exported is drawn from the same
//! window of its whole result (`visual.rows`) as on screen. A table, a multi-row card, a slicer
//! (its items; a hierarchy's top-level items), a matrix with row fields (its body rows), or a
//! column, bar, combo, line or area chart or a waterfall with a breakdown (its categories; a
//! chart split into small multiples, its multiples) whose result has more rows than the snapshot
//! gives reads a window from a little above the reader's first item.
//! Role: find row visual

use serde_json::Value;

/// Rows one window holds (the engine's cap, the snapshot's rows of a visual).
pub const WINDOW: usize = 1_000;
/// Rows read above the first row in view, so a scroll back up stays within the window.
pub const ABOVE: usize = 200;
/// Most rows a table shows at once (`grid_table`'s cap), the rows a window must hold from the
/// first one in view.
pub const IN_VIEW: usize = 201;
/// Small multiples read above the first in view, and most a grid shows at once (36 panels): a
/// chart split into small multiples reads its windows by multiples.
pub const MULTIPLES_ABOVE: usize = 12;
pub const MULTIPLES_IN_VIEW: usize = 36;

/// A visual that has rows past those the snapshot gives: its rows in the snapshot that a window
/// is not needed for (none for a matrix, a chart or a hierarchy slicer: their body rows,
/// categories or items are read in windows from the first) and whether its windows are ranges
/// of small multiples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Further {
    pub given: usize,
    pub multiples: bool,
}

impl Further {
    /// The items read above the first in view, and the most in view at once.
    pub fn reach(&self) -> (usize, usize) {
        if self.multiples {
            (MULTIPLES_ABOVE, MULTIPLES_IN_VIEW)
        } else {
            (ABOVE, IN_VIEW)
        }
    }

    /// The offset of the window to read for a reader whose first item in view is `first`:
    /// `None` when the snapshot's rows hold every row in view.
    pub fn window_from(&self, first: usize) -> Option<usize> {
        let (above, in_view) = self.reach();
        (first.saturating_add(in_view) > self.given).then(|| first.saturating_sub(above))
    }
}

/// Whether visual type `kind` scrolls its categories (the engine's `category_chart`).
pub fn category_chart(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "linechart"
            | "areachart"
            | "stackedareachart"
            | "hundredpercentstackedareachart"
            | "clusteredcolumnchart"
            | "columnchart"
            | "stackedcolumnchart"
            | "hundredpercentstackedcolumnchart"
            | "clusteredbarchart"
            | "barchart"
            | "stackedbarchart"
            | "hundredpercentstackedbarchart"
            | "lineclusteredcolumncombochart"
            | "linestackedcolumncombochart"
            | "waterfallchart"
    )
}

/// Whether a visual of type `kind` and data `d` reads its windows by item, not by row: a
/// chart (its categories) or a hierarchy slicer (its top-level items), whose rows are not one to
/// one with its scroll bar's.
fn by_item(kind: &str, d: &Value) -> bool {
    let slicer = matches!(kind, "slicer" | "listSlicer" | "advancedSlicerVisual");
    let fields = d.get("columns").and_then(Value::as_array).map_or(0, Vec::len);
    category_chart(kind) || (slicer && fields > 1)
}

/// Whether a visual of type `kind` and data `d` reads its rows in windows: a table, a multi-row
/// card, a slicer (its items listed, as tiles or buttons; a hierarchy's top-level items), a
/// matrix with row fields (its body rows), or a column, bar, combo, line or area chart or a
/// waterfall with a breakdown (its categories).
fn windowed(kind: &str, d: &Value) -> bool {
    let columns = d.get("columns").and_then(Value::as_array);
    let has = |role: &str| {
        columns.into_iter().flatten().any(|c| {
            c.get("role")
                .and_then(Value::as_str)
                .is_some_and(|r| r.eq_ignore_ascii_case(role))
        })
    };
    if kind.eq_ignore_ascii_case("waterfallChart") {
        return has("Breakdown");
    }
    if category_chart(kind) {
        return true;
    }
    match kind {
        "tableEx" | "multiRowCard" => true,
        "slicer" | "listSlicer" | "advancedSlicerVisual" => columns.is_some_and(|c| !c.is_empty()),
        "pivotTable" => has("Rows"),
        _ => false,
    }
}

/// Whether visual `v` of a snapshot's page (its `type`, `data` and `format`) has rows past
/// those the snapshot gives, read in windows.
pub fn further(v: &Value) -> Option<Further> {
    let d = v.get("data")?;
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    if d.get("status").and_then(Value::as_str) != Some("ok") || !windowed(kind, d) {
        return None;
    }
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let all = d
        .get("total_rows")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    // a chart sorted by its values counts no rows past those it gives: it says it has more
    // (`truncated`)
    let more = match all {
        Some(all) => all > given,
        None => by_item(kind, d) && d.get("truncated").and_then(Value::as_bool) == Some(true),
    };
    more.then(|| Further {
        // a matrix's body rows, a chart's categories and a hierarchy slicer's items are not its
        // data rows: all read in windows
        given: if kind == "pivotTable" || by_item(kind, d) {
            0
        } else {
            given
        },
        multiples: v.pointer("/format/small_multiples/column").is_some(),
    })
}

/// Where window `d` (the `data` of `visual.rows`, asked from `asked`) lies among the visual's
/// items, and how many it holds: a matrix's body rows, a chart's categories, a waterfall's steps
/// (from its first category's first step), its small multiples, else its rows.
pub fn window_span(d: &Value, asked: usize) -> (usize, usize) {
    let n = |p: &str| {
        d.pointer(p)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    };
    match (
        n("/categories/steps/offset"),
        n("/categories/offset"),
        n("/multiples/offset"),
    ) {
        (Some(o), _, _) => (o, n("/categories/steps/count").unwrap_or(0)),
        (None, Some(o), _) => (o, n("/categories/count").unwrap_or(0)),
        (None, None, Some(o)) => (o, n("/multiples/count").unwrap_or(0)),
        (None, None, None) => (
            asked,
            n("/body/count").unwrap_or_else(|| d.get("rows").and_then(Value::as_array).map_or(0, Vec::len)),
        ),
    }
}

/// Whether window `d`, asked from `asked`, holds every item in view from `first` (`in_view` of
/// them), or ends the result after `first`.
pub fn covers(d: &Value, asked: usize, first: usize, in_view: usize) -> bool {
    let (offset, rows) = window_span(d, asked);
    let ends = d.get("truncated").and_then(Value::as_bool) == Some(false);
    offset <= first && (ends || first.saturating_add(in_view) <= offset.saturating_add(rows.max(1)))
}
