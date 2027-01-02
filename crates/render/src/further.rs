//! Which visuals of a page read their rows past those the snapshot gives, and from where (#35):
//! the one rule the app's windows (`crates/ui/src/visual_rows.rs`) and the exports
//! (`report.render`, `report.export_pdf`) follow, so a visual exported is drawn from the same
//! window of its whole result (`visual.rows`) as on screen. A table, a multi-row card, a slicer
//! (its items; a hierarchy's top-level items), a matrix with row fields (its body rows), or a
//! column, bar, combo, line or area chart or a waterfall with a breakdown (its categories; a
//! chart split into small multiples, its multiples) whose result has more rows than the snapshot
//! gives reads a window from a little above the reader's first item. BIcraft's List slicer and its
//! Card of a card per value read theirs as a slicer and a multi-row card do; a ranking ranks the
//! rows given.
//! Role: find row visual

use std::collections::HashMap;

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

/// Whether visual type `kind` scrolls its categories along a scroll bar: column, bar and combo charts, a waterfall
/// (with a breakdown), and line and area charts over a categorical axis.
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

/// Whether visual `v` is one of BIcraft's whose layout takes a window of its rows: its List slicer, and its Card with a
/// card for each value of a category, unless it ranks them (`chart_pack::window`).
fn own_windowed(v: &Value, d: &Value) -> bool {
    let of = |k: &str| v.pointer(&format!("/chart_pack/{k}"));
    let columns = d.get("columns").and_then(Value::as_array);
    let mut roles = columns
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("role")?.as_str());
    match of("kind").and_then(Value::as_str) {
        Some("slicer") => columns.is_some_and(|c| c.len() == 1),
        Some("card") => {
            of("options/rankShow") != Some(&Value::Bool(true))
                && roles.any(|r| r.eq_ignore_ascii_case("category"))
        }
        _ => false,
    }
}

/// Whether visual `v` of a snapshot's page (its `type`, `data` and `format`) has rows past
/// those the snapshot gives, read in windows.
pub fn further(v: &Value) -> Option<Further> {
    let d = v.get("data")?;
    let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
    if d.get("status").and_then(Value::as_str) != Some("ok") || !(windowed(kind, d) || own_windowed(v, d)) {
        return None;
    }
    let given = d.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let all = crate::data::whole_rows(d);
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

/// Why a visual drawn from data that ends before its result (`cut`) says so when nothing reads
/// its rows past the snapshot's: a pie, a treemap, a map or a scatter chart draws the first ones.
pub(crate) fn first_only(v: &Value, cut: bool) -> Option<&'static str> {
    (cut && further(v).is_none()).then_some("this visual draws the first rows")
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

/// How many rows of result `d` can be read, when it says that the rest cannot
/// (`data.unread.from`, the first row not read).
pub fn read_to(d: &Value) -> Option<usize> {
    usize::try_from(d.pointer("/unread/from")?.as_u64()?).ok()
}

/// The visuals of page `page` of `snap` that have rows past those it gives, for a page drawn from
/// the snapshot alone ([`crate::RenderOptions::unread`]).
pub fn given_only(snap: &Value, page: usize) -> HashMap<String, String> {
    let visuals = snap
        .pointer("/report/pages")
        .and_then(|p| p.get(page)?.get("visuals")?.as_array());
    let name = |v: &Value| v.get("name").and_then(Value::as_str).map(str::to_string);
    let more = visuals.into_iter().flatten().filter(|v| further(v).is_some());
    more.filter_map(|v| {
        Some((
            name(v)?,
            "this view holds the first rows of each visual".to_string(),
        ))
    })
    .collect()
}

/// The item a reader scrolled to `first` sees of the visual whose window is `d`: the last row read
/// when `first` lies past it.
pub fn within(d: &Value, first: usize) -> usize {
    read_to(d).map_or(first, |n| first.min(n.saturating_sub(1)))
}

/// The rows of a visual that are not read: how many are, of how many when that is known, and why
/// the rest is not. The visual says so under what it draws, and its
/// [`note`](crate::VisualNote::note) says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub read: usize,
    pub all: Option<usize>,
    pub why: String,
}

impl Unread {
    /// Of a visual drawn from `d`: past what `d` says is read (`data.unread`), or past the rows it
    /// gives when its windows were `refused`.
    pub fn of(d: &Value, refused: Option<&str>) -> Option<Unread> {
        let n = |v: Option<&Value>| usize::try_from(v?.as_u64()?).ok();
        let all = n(d.get("total_rows"));
        if let Some(read) = read_to(d) {
            let why = d.pointer("/unread/why").and_then(Value::as_str).unwrap_or("");
            return Some(Unread {
                read,
                all,
                why: why.to_string(),
            });
        }
        Some(Unread {
            read: d.get("rows").and_then(Value::as_array).map_or(0, Vec::len),
            all,
            why: refused?.to_string(),
        })
    }

    /// What the visual's note says.
    pub fn note(&self) -> String {
        let of = self.all.map(|n| format!(" of {n}")).unwrap_or_default();
        format!("only the first {} rows{of} are read: {}", self.read, self.why)
    }
}

/// Whether window `d`, asked from `asked`, holds every item in view from `first` (`in_view` of
/// them), or ends the result, or what is read of it, after `first`.
pub fn covers(d: &Value, asked: usize, first: usize, in_view: usize) -> bool {
    let (offset, rows) = window_span(d, asked);
    let held = offset.saturating_add(rows);
    let ends = d.get("truncated").and_then(Value::as_bool) == Some(false)
        || read_to(d).is_some_and(|n| rows > 0 && n <= held);
    offset <= first && (ends || first.saturating_add(in_view) <= offset.saturating_add(rows.max(1)))
}
