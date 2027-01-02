//! Tables and matrices: header, rows that fit, totals; conditional formatting (backgrounds,
//! font colors, data bars, icons, web URLs) and column styles. Ported from the live viewer's
//! `gridTable`, `tableBody` and `matrixBody`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::canvas::{Base, Canvas, CellTag, LinkTo, Part, Rgb, Text};
use crate::charts::{Bx, font};
use crate::data::{
    CellStyle, Col, Ctx, Dataset, Fmt, LevelTotal, Rc, SparkStyle, amount, clampf, cmp_col, is_num_col,
    put_key, spark_points, spark_x,
};
use crate::fmt::{fmt_cell, fmt_parts, fmt_val, plain_cell};
use crate::kept_grid::Kept;

/// One cell of the grid.
#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub t: String,
    pub bold: bool,
    pub ind: usize,
    pub bg: Option<Rgb>,
    pub fg: Option<Rgb>,
    pub bar: Option<(f32, f32, Rgb)>,
    /// The data bar's axis line (place in the cell, colour).
    pub bar_axis: Option<(f32, Rgb)>,
    /// Show bar only: no text.
    pub bar_only: bool,
    /// An icon set's icon, or an image URL (Icons › Field value): (name or `data:` URL,
    /// position, alignment).
    pub icon: Option<(String, String, String)>,
    pub url: Option<Arc<str>>,
    /// An Image URL field's image, drawn in place of its text.
    pub img: Option<CellImage>,
    /// A matrix row header's +/- button: `Some(true)` expanded (−), `Some(false)` collapsed (+).
    pub btn: Option<bool>,
    /// A sparkline drawn in the cell: its points' values, their places on the column's X range
    /// (0–1, when it has one) and look.
    pub spark: Option<(Vec<Option<f64>>, Option<Vec<f32>>, SparkStyle)>,
    /// A sparkline's tooltip per point: its X and its value, as text.
    pub spark_tips: Vec<(String, String)>,
    /// The value the cell shows, without its formatting (`fmt::plain_cell`), for Copy value
    /// (G190); `None`: a cell that shows no data value (a header, a label such as Total).
    pub value: Option<String>,
}

/// A cell's decoded image.
#[derive(Clone)]
pub struct CellImage(Arc<crate::imgs::Image>);

impl std::fmt::Debug for CellImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CellImage{:?}", self.0.size())
    }
}

/// Height Power BI Desktop 2.160.1151.0 gives a table row holding images: its default image
/// height (75 px) and the cell's padding (78 px measured; docs/formats/value-styles.md).
const IMAGE_ROW_H: f32 = 78.0;
/// Highest image drawn in a cell (Desktop's default image height).
const IMAGE_H: f32 = 75.0;

/// The cell of an Image URL field's value `x`: its image (none when the URL is not one Desktop
/// draws), never its text.
fn image_cell(x: &Value) -> Cell {
    Cell {
        img: x
            .as_str()
            .and_then(crate::imgs::from_data_url)
            .map(|i| CellImage(Arc::new(i))),
        ..Cell::default()
    }
}

/// Whether an icon is an image URL (Icons › Field value), which Desktop draws in a table's text
/// cells only.
fn url_icon(icon: &Option<(String, String, String)>) -> bool {
    icon.as_ref().is_some_and(|i| i.0.starts_with("data:"))
}

/// The cell of value `x` in sparkline column `st`: the small chart, no text; each point's X and
/// value written out for its tooltip.
fn spark_cell(x: &Value, st: &SparkStyle, ctx: &Ctx<'_>) -> Cell {
    // its points were not all read
    if x.get("missing") == Some(&Value::Bool(true)) {
        return Cell::text(not_computed(ctx));
    }
    let pts = x.get("sparkline").and_then(Value::as_array);
    let at = match st.domain {
        Some((lo, hi)) => pts.and_then(|pts| {
            pts.iter()
                .take(100)
                .map(|p| {
                    let v = spark_x(p)?;
                    Some(if hi > lo {
                        ((v - lo) / (hi - lo)) as f32
                    } else {
                        0.5
                    })
                })
                .collect::<Option<Vec<f32>>>()
        }),
        // a text X axis: each point at its value's place among the column's X values (Desktop
        // 2.160.1233.0)
        None => pts.and_then(|pts| {
            let last = st.xs.len().checked_sub(1)?;
            pts.iter()
                .take(100)
                .map(|p| {
                    let key = p.get(0).unwrap_or(&Value::Null).to_string();
                    let j = st.xs.iter().position(|k| *k == key)?;
                    Some(if last == 0 { 0.5 } else { j as f32 / last as f32 })
                })
                .collect::<Option<Vec<f32>>>()
        }),
    };
    let spark_tips = x
        .get("sparkline")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(100)
        .map(|p| {
            let text = |v: Option<&Value>| fmt_cell(v.unwrap_or(&Value::Null), None, &ctx.loc, false);
            (text(p.get(0)), text(p.get(1)))
        })
        .collect();
    Cell {
        spark: spark_points(x).map(|p| (p, at, st.clone())),
        spark_tips,
        ..Cell::default()
    }
}

/// The X of point `i` of `n` in a sparkline box at `x`, `w` wide: the middle of its column, its
/// place `xs` on the column's X range (a line over dates or numbers), else evenly spread.
fn spark_px(x: f32, w: f32, n: usize, i: usize, xs: Option<&[f32]>, st: &SparkStyle) -> f32 {
    let n = n.max(1);
    if st.column {
        // columns at their X's place, the first one's left at the box's left and the last one's
        // right at its right (Desktop 2.160.1233.0)
        match xs.and_then(|a| a.get(i)) {
            Some(t) => {
                let bw = spark_bar_w(w, n, xs, st);
                x + t.clamp(0.0, 1.0) * (w - bw).max(0.0) + bw / 2.0
            }
            None => x + (i as f32 + 0.5) * w / n as f32,
        }
    } else if let Some(t) = xs.and_then(|a| a.get(i)) {
        x + t.clamp(0.0, 1.0) * w
    } else if n == 1 {
        x + w / 2.0
    } else {
        x + i as f32 * w / (n - 1) as f32
    }
}

/// The width of a column sparkline's columns in a box `w` wide with `n` points: placed on the
/// column's X values, 0.8 of the box's share of each value, at least 1.6 px (Power BI Desktop
/// 2.160.1233.0: 10.2 px for 8 letters on 102 px, 1.6 px for 60 days on 92 px; the 1.6 px floor
/// is BIcraft's reading of that second case); else 0.7 of each point's share.
fn spark_bar_w(w: f32, n: usize, xs: Option<&[f32]>, st: &SparkStyle) -> f32 {
    let w = w.max(0.0);
    if xs.is_some() {
        let slots = st.xs.len().max(n).max(1) as f32;
        (w / slots * 0.8).max(1.6).min(w)
    } else {
        (w / n.max(1) as f32 * 0.7).max(1.0)
    }
}

/// The box a sparkline is drawn in, in a cell at (`x`, `y`) of `w` × `h` with padding `pad`.
fn spark_box(x: f32, y: f32, w: f32, h: f32, pad: f32) -> (f32, f32, f32, f32) {
    let inset = (h * 0.18).max(2.0);
    (
        x + pad,
        y + inset,
        (w - pad * 2.0).max(0.0),
        (h - inset * 2.0).max(0.0),
    )
}

/// The tooltips of a sparkline cell's points (`c.spark_tips`) as hits over the cell at (`x`,
/// `y`), `w` × `h`: one strip of the cell's height per point, from halfway to the point before
/// to halfway to the next; a click on one does what `action` does (the row's selection).
#[allow(clippy::too_many_arguments)]
fn spark_hits(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    c: &Cell,
    (x, y, w, h): (f32, f32, f32, f32),
    pad: f32,
    action: &crate::hits::HitAction,
) {
    let Some((ys, xs, st)) = &c.spark else { return };
    if c.spark_tips.is_empty() || !ctx.ix.on() {
        return;
    }
    let (bx, _, bw, _) = spark_box(x, y, w, h, pad);
    let n = ys.len();
    let at = |i: usize| spark_px(bx, bw, n, i, xs.as_deref(), st);
    for (i, (xt, yt)) in c.spark_tips.iter().enumerate().take(n) {
        if !ys.get(i).is_some_and(|v| v.is_some_and(f64::is_finite)) {
            continue;
        }
        let here = at(i);
        let left = if i == 0 { x } else { (at(i - 1) + here) / 2.0 };
        let right = if i + 1 >= n {
            x + w
        } else {
            (at(i + 1) + here) / 2.0
        };
        if right <= left {
            continue;
        }
        let shape = crate::hits::HitShape::Rect {
            x: left,
            y,
            w: right - left,
            h,
        };
        let tip = vec![(st.x_name.clone(), xt.clone()), (st.y_name.clone(), yt.clone())];
        cv.hit(ctx.ix.hit(shape, action.clone(), tip));
    }
}

/// Least width of a sparkline column (in text pixels): room for a few points.
const SPARK_W: f32 = 7.0;

/// A sparkline in the box (x, y, w, h): a line through the points (a blank breaks it) or a
/// column per point from zero, with the markers its look asks for (every point, highest, lowest,
/// first, last, negative, isolated). A line with `xs` (each point's place on the column's X
/// range, 0–1) puts its points there, as Desktop does over dates and numbers; else evenly.
pub fn draw_spark(
    cv: &mut Canvas,
    b: (f32, f32, f32, f32),
    ys: &[Option<f64>],
    xs: Option<&[f32]>,
    st: &SparkStyle,
    accent: Rgb,
) {
    let (x, y, w, h) = b;
    let vals: Vec<f64> = ys.iter().flatten().copied().filter(|v| v.is_finite()).collect();
    if vals.is_empty() || w < 2.0 || h < 2.0 {
        return;
    }
    let mut lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let mut hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if st.column {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    let span = if hi > lo { hi - lo } else { 1.0 };
    let n = ys.len().max(1);
    let color = st.color.unwrap_or(accent);
    let py = |v: f64| -> f32 {
        let t = if hi > lo { ((v - lo) / span) as f32 } else { 0.5 };
        y + h - t.clamp(0.0, 1.0) * h
    };
    let px = |i: usize| spark_px(x, w, n, i, xs, st);
    if st.column {
        let bw = spark_bar_w(w, n, xs, st);
        let zero = py(0.0);
        for (i, v) in ys.iter().enumerate() {
            let Some(v) = v.filter(|v| v.is_finite()) else {
                continue;
            };
            let top = py(v);
            let (a, bot) = if top < zero { (top, zero) } else { (zero, top) };
            cv.rect(px(i) - bw / 2.0, a, bw, (bot - a).max(1.0), color, 1.0);
        }
    } else {
        let mut run: Vec<(f32, f32)> = Vec::new();
        for (i, v) in ys.iter().enumerate() {
            match v.filter(|v| v.is_finite()) {
                Some(v) => run.push((px(i), py(v))),
                None => {
                    if run.len() > 1 {
                        cv.polyline(&run, color, 1.0, st.width, None);
                    }
                    run.clear();
                }
            }
        }
        if run.len() > 1 {
            cv.polyline(&run, color, 1.0, st.width, None);
        } else if let Some((cx, cy)) = run.first() {
            cv.circle(*cx, *cy, st.width.max(1.5), Some((color, 1.0)), None);
        }
    }
    if st.markers == 0 {
        return;
    }
    let shown: Vec<(usize, f64)> = ys
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.filter(|v| v.is_finite()).map(|v| (i, v)))
        .collect();
    let mut at: Vec<usize> = Vec::new();
    let pick = |bit: u32| st.markers & bit != 0;
    if pick(1) {
        at.extend(shown.iter().map(|(i, _)| *i));
    }
    if pick(2)
        && let Some((i, _)) = shown.iter().copied().reduce(|a, b| if b.1 > a.1 { b } else { a })
    {
        at.push(i);
    }
    if pick(4)
        && let Some((i, _)) = shown.iter().copied().reduce(|a, b| if b.1 < a.1 { b } else { a })
    {
        at.push(i);
    }
    if pick(8)
        && let Some((i, _)) = shown.first()
    {
        at.push(*i);
    }
    if pick(16)
        && let Some((i, _)) = shown.last()
    {
        at.push(*i);
    }
    if pick(32) {
        at.extend(shown.iter().filter(|(_, v)| *v < 0.0).map(|(i, _)| *i));
    }
    // isolated: a point with no point next to it on either side
    if pick(128) {
        let blank = |i: Option<usize>| {
            i.and_then(|i| ys.get(i))
                .is_none_or(|v| !v.is_some_and(f64::is_finite))
        };
        at.extend(
            shown
                .iter()
                .filter(|(i, _)| blank(i.checked_sub(1)) && blank(i.checked_add(1)))
                .map(|(i, _)| *i),
        );
    }
    at.sort_unstable();
    at.dedup();
    let mc = st.marker_color.unwrap_or(color);
    let r = st.marker_size / 2.0;
    for i in at {
        let Some(v) = ys.get(i).copied().flatten() else {
            continue;
        };
        let (cx, cy) = (px(i), py(v));
        match st.marker_shape.as_str() {
            "square" => cv.rect(cx - r, cy - r, r * 2.0, r * 2.0, mc, 1.0),
            "diamond" => cv.polygon(&[(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)], mc, 1.0),
            "triangle" => cv.polygon(&[(cx, cy - r), (cx + r, cy + r), (cx - r, cy + r)], mc, 1.0),
            "x" => {
                cv.line(cx - r, cy - r, cx + r, cy + r, mc, 1.5, None);
                cv.line(cx - r, cy + r, cx + r, cy - r, mc, 1.5, None);
            }
            "plus" => {
                cv.line(cx - r, cy, cx + r, cy, mc, 1.5, None);
                cv.line(cx, cy - r, cx, cy + r, mc, 1.5, None);
            }
            "shortDash" => cv.rect(cx - r * 0.6, cy - 0.75, r * 1.2, 1.5, mc, 1.0),
            "longDash" => cv.rect(cx - r, cy - 0.75, r * 2.0, 1.5, mc, 1.0),
            _ => cv.circle(cx, cy, r, Some((mc, 1.0)), None),
        }
    }
}

impl Cell {
    fn text(t: impl Into<String>) -> Cell {
        Cell {
            t: t.into(),
            ..Cell::default()
        }
    }
    fn styled(t: String, st: Option<&CellStyle>, cs: Option<&(Option<Rgb>, Option<Rgb>)>) -> Cell {
        Cell {
            t,
            bg: st.and_then(|s| s.bg).or(cs.and_then(|c| c.0)),
            fg: st.and_then(|s| s.fg).or(cs.and_then(|c| c.1)),
            bar: st.and_then(|s| s.bar),
            bar_axis: st.and_then(|s| s.bar_axis),
            bar_only: st.is_some_and(|s| s.bar_only),
            icon: st.and_then(|s| s.icon.clone()),
            url: st.and_then(|s| s.url.clone()),
            ..Cell::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Head {
    pub t: String,
    pub num: bool,
    /// Drawn bold (a matrix's total column).
    pub bold: bool,
}

/// Most columns of a matrix's column groups: the snapshot's rows of a visual
/// (`SnapshotLimits::data_rows_per_visual`, 1,000) hold at most as many column members, each
/// expanded one adding its subtotal. Past [`WINDOW_FROM`] only a window of them gets its cells.
pub const MAX_MATRIX_COLUMNS: usize = 2 * MAX_GRID_ROWS;
/// Columns of column groups whose cells a matrix builds, every one (the cap before the column
/// window, #35); past them, the columns in view and the last ones ([`ColWindow`]).
const WINDOW_FROM: usize = 60;
/// Body rows that size a windowed matrix's columns, with their header and the total row
/// (BIcraft's choice: a bounded sample, the same in every window).
const WIDTH_SAMPLE_ROWS: usize = 8;
/// Most cells of those rows: a matrix with more columns samples fewer rows (one at least).
const WIDTH_SAMPLE_CELLS: usize = 25_000;
/// Most levels of a matrix's row or column hierarchy drawn (the engine evaluates as many).
const MAX_MATRIX_LEVELS: usize = 8;
const ICON_GREEN: Rgb = Rgb(0x1a, 0xab, 0x40);
const ICON_AMBER: Rgb = Rgb(0xf2, 0xc8, 0x11);
const ICON_RED: Rgb = Rgb(0xd6, 0x45, 0x54);
const ICON_GRAY: Rgb = Rgb(0x8a, 0x88, 0x86);

/// A cell's image size: its natural size, no higher than Desktop's image height.
fn image_size(img: &CellImage) -> (f32, f32) {
    let (w, h) = img.0.size();
    let k = if h > IMAGE_H { IMAGE_H / h } else { 1.0 };
    (w * k, h * k)
}

/// A cell's icon in a `size` box at (x, y): an icon set's, or the image of a `data:` URL
/// (Icons › Field value).
fn cell_icon(cv: &mut Canvas, name: &str, x: f32, y: f32, size: f32) {
    if name.starts_with("data:") {
        if let Some(img) = crate::imgs::from_data_url(name) {
            crate::draw_image(cv, &img, x, y, size, size, 1.0, None);
        }
    } else {
        cv.upright(x, size, |cv| draw_icon(cv, name, x, y, size));
    }
}

/// A conditional-format icon (Desktop's icon sets) in a `size` box at (x, y).
pub fn draw_icon(cv: &mut Canvas, name: &str, x: f32, y: f32, size: f32) {
    let n = name.to_lowercase();
    let has = |k: &str| n.contains(k);
    let ends = |k: &str| n.ends_with(k);
    let level = if has("gray") || has("grey") {
        "gray"
    } else if has("high") || has("upright") || ends("up") || has("check") || has("full") || has("green") {
        "high"
    } else if has("low")
        || has("downright")
        || ends("down")
        || has("cross")
        || has("empty")
        || has("red")
        || ends("x")
    {
        "low"
    } else {
        "mid"
    };
    let color = match level {
        "gray" => ICON_GRAY,
        "high" => ICON_GREEN,
        "low" => ICON_RED,
        _ => ICON_AMBER,
    };
    let k = size / 16.0;
    let t = tiny_skia::Transform::from_translate(x, y).pre_scale(k, k);
    let fill = |cv: &mut Canvas, d: &str, c: Rgb, a: f32| {
        if let Some(p) = crate::canvas::svg_path(d) {
            cv.fill_path_tf(&p, c, a, t);
        }
    };
    let stroke = |cv: &mut Canvas, d: &str, c: Rgb, w: f32, rot: f32| {
        if let Some(p) = crate::canvas::svg_path(d) {
            cv.stroke_tf(
                &p,
                c,
                w,
                t.pre_concat(tiny_skia::Transform::from_rotate_at(rot, 8.0, 8.0)),
            );
        }
    };
    if has("arrow") {
        let rot = if has("upright") {
            -45.0
        } else if has("downright") {
            45.0
        } else if ends("up") {
            -90.0
        } else if ends("down") {
            90.0
        } else {
            0.0
        };
        stroke(cv, "M2 8h10M8.5 4l4 4-4 4", color, 2.2, rot);
    } else if has("triangle") {
        let d = match level {
            "high" => "M8 2.5l6 10H2z",
            "low" => "M8 13.5l6-10H2z",
            _ => "M3 6.5h10v3H3z",
        };
        fill(cv, d, color, 1.0);
    } else if has("flag") {
        stroke(cv, "M4 2v12", Rgb(0x60, 0x5e, 0x5c), 1.4, 0.0);
        fill(cv, "M4.7 2.5h8l-2 3 2 3h-8z", color, 1.0);
    } else if has("star") {
        let d = "M8 1.5l1.9 4.2 4.6.5-3.4 3.1 1 4.5L8 11.5l-4.1 2.3 1-4.5-3.4-3.1 4.6-.5z";
        if level != "low" {
            fill(cv, d, ICON_AMBER, if level == "mid" { 0.45 } else { 1.0 });
        }
        stroke(cv, d, ICON_AMBER, 1.0, 0.0);
    } else if has("sign") && level == "mid" {
        fill(cv, "M8 2l6.5 11.5h-13z", color, 1.0);
    } else if has("sign") && level == "low" {
        fill(cv, "M8 1.5l6.5 6.5L8 14.5 1.5 8z", color, 1.0);
    } else if has("symbol") || has("check") || has("cross") || has("exclamation") {
        fill(cv, "M8 1.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13z", color, 1.0);
        let mark = match level {
            "high" => "M5 8.2l2 2 4-4.4",
            "low" => "M5.5 5.5l5 5M10.5 5.5l-5 5",
            _ => "M8 4.5v4.5M8 11v.2",
        };
        stroke(cv, mark, Rgb::WHITE, 1.8, 0.0);
    } else {
        fill(cv, "M8 2a6 6 0 1 0 0 12 6 6 0 0 0 0-12z", color, 1.0);
        if has("traffic") {
            stroke(
                cv,
                "M8 2a6 6 0 1 0 0 12 6 6 0 0 0 0-12z",
                Rgb(0x25, 0x24, 0x23),
                1.5,
                0.0,
            );
        }
    }
}

/// Table/matrix layout settings from the snapshot's `format.table` (theme and visual):
/// grid row padding, value and header font sizes (pt), explicit column widths (by grid column)
/// and the sorted grid columns.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub row_padding: Option<f32>,
    /// The parts' colours, fills, bold and alignment set by the report or its theme.
    pub style: TableStyle,
    /// Per grid column, the alignment its column formatting sets (`left`, `center`, `right`).
    pub align: HashMap<usize, Align>,
    /// The width of every column without its own, when auto-size is off
    /// (`columnHeaders.autoSizeColumnWidth` false with `defaultColumnWidth`).
    pub default_width: Option<f32>,
    pub font_pt: Option<f32>,
    pub header_pt: Option<f32>,
    pub widths: HashMap<usize, f32>,
    /// (grid column, descending)
    pub sort: Vec<(usize, bool)>,
    /// A table's header cells are regions of the hit map (`head_hits`: the table of Show as a
    /// table, whose headers sort it), as a matrix's always are.
    pub head_hits: bool,
    /// Rows of the whole grid when more than those drawn (the engine's `total_rows`): the
    /// scrollbar's content.
    pub rows: Option<usize>,
    /// The whole grid has more rows than `rows` can say ([`Dataset::over`]).
    pub over: bool,
    /// The first body row shown, when the rows overflow (the reader's scroll position,
    /// `RenderOptions::scroll`, counted in the whole grid); clamped so that the last row given
    /// ends the body, or the last row of the whole grid when [`Layout::further`].
    pub first: usize,
    /// The whole grid's rows before the body's first: a window of a table's rows read past the
    /// snapshot's (`visual.rows`, #35); 0 otherwise.
    pub offset: usize,
    /// The app reads the rows past those given as the reader scrolls (`RenderOptions::read_further`):
    /// the scroll range spans every row of the whole grid ([`Layout::rows`]), and the rows in view
    /// that the body does not hold are left blank until they come.
    pub further: bool,
    /// The first column shown, when the columns are wider than the visual (the reader's
    /// sideways scroll position, `RenderOptions::scroll` under `hits::across_key`); clamped so
    /// that the last column ends the grid.
    pub first_col: usize,
    /// Per grid column, the data column of the measure (or aggregated column) its cells show:
    /// a click on such a cell selects the row and names that value, which See records follows.
    pub value_cols: Vec<Option<usize>>,
    /// A matrix's row headers, per body row: the member path and its +/- state (`None` inside:
    /// no button); `None`: a total row. Each becomes a menu hit (and a button hit).
    pub row_menu: Arc<Vec<Option<(Vec<Value>, Option<bool>)>>>,
    /// A matrix's row headers as data points, per body row: the member's point (its row
    /// members' values) and its tooltip; a click selects it, the right click opens the menu.
    pub row_heads: Arc<Vec<Option<(crate::hits::Point, Vec<(String, String)>)>>>,
    /// A matrix's value cells as data points, per body row: each cell's grid column, its point
    /// (the row members' and the column members' values) and its tooltip.
    pub cell_hits: Arc<Vec<Vec<CellHit>>>,
    /// A wide matrix's column window: the rows hold the cells of these columns only.
    pub window: Option<ColWindow>,
    /// The formatted rows, kept with their columns' widths.
    pub kept: Option<Arc<Kept>>,
}

/// A wide matrix's column window (#35): the grid columns whose cells the body and total rows
/// hold (the columns in view, from the reader's first one, and the last ones, which end the
/// scroll range), and every grid column's natural width, measured over a sample of the rows, so
/// that the columns out of the window still give the scroll range and the thumb.
#[derive(Debug, Clone, Default)]
pub struct ColWindow {
    /// The grid column of each of a row's cells, ascending (the row headers' column 0 first).
    pub cols: Vec<usize>,
    /// Every grid column's natural width.
    pub widths: Vec<f32>,
}

/// A cell's horizontal alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    fn of(v: &Value) -> Option<Align> {
        match v.as_str()?.to_ascii_lowercase().as_str() {
            "left" => Some(Align::Left),
            "center" | "centre" => Some(Align::Center),
            "right" => Some(Align::Right),
            _ => None,
        }
    }
}

/// One part of a table (header, row headers, total): what the report sets, else the look's.
#[derive(Debug, Clone, Default)]
pub struct PartStyle {
    pub color: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub bold: Option<bool>,
    pub align: Option<Align>,
}

impl PartStyle {
    fn of(v: &Value) -> PartStyle {
        PartStyle {
            color: Rgb::from_value(v.get("color").unwrap_or(&Value::Null)),
            bg: Rgb::from_value(v.get("background").unwrap_or(&Value::Null)),
            bold: v.get("bold").and_then(Value::as_bool),
            align: v.get("alignment").and_then(Align::of),
        }
    }
}

/// A table's part styles (`format.table`: `header`, `row_headers`, `total`, `values`).
#[derive(Debug, Clone, Default)]
pub struct TableStyle {
    pub header: PartStyle,
    pub row_headers: PartStyle,
    pub total: PartStyle,
    /// Value cells' (text, fill) on the first row and every other one.
    pub primary: (Option<Rgb>, Option<Rgb>),
    /// Value cells' (text, fill) on the rows between them.
    pub secondary: (Option<Rgb>, Option<Rgb>),
}

impl TableStyle {
    fn of(t: &Value) -> TableStyle {
        let c = |o: &Value, k: &str| Rgb::from_value(o.get(k).unwrap_or(&Value::Null));
        let v = t.get("values").unwrap_or(&Value::Null);
        let (fc, bc) = (c(v, "color"), c(v, "background"));
        TableStyle {
            header: PartStyle::of(t.get("header").unwrap_or(&Value::Null)),
            row_headers: PartStyle::of(t.get("row_headers").unwrap_or(&Value::Null)),
            total: PartStyle::of(t.get("total").unwrap_or(&Value::Null)),
            primary: (c(v, "color_primary").or(fc), c(v, "background_primary").or(bc)),
            secondary: (
                c(v, "color_secondary").or(fc),
                c(v, "background_secondary").or(bc),
            ),
        }
    }
}

/// A matrix value cell as a data point: (grid column, point, tooltip rows, the data column of
/// its value, which See records follows).
pub type CellHit = (usize, crate::hits::Point, Vec<(String, String)>, Option<usize>);

impl Layout {
    /// Reads `format.table`; `col_of` maps a data column to its grid column.
    pub fn of(f: &Fmt, col_of: &dyn Fn(usize) -> Option<usize>) -> Layout {
        let t = f.raw.get("table").unwrap_or(&Value::Null);
        let num =
            |k: &str, lo: f64, hi: f64| t.get(k).and_then(Value::as_f64).map(|x| x.clamp(lo, hi) as f32);
        let idx = |e: &Value| {
            e.get("column")
                .and_then(Value::as_u64)
                .and_then(|c| usize::try_from(c).ok())
                .and_then(col_of)
        };
        let mut widths = HashMap::new();
        for e in t
            .get("column_widths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(200)
        {
            if let (Some(i), Some(w)) = (idx(e), e.get("width").and_then(Value::as_f64)) {
                widths.insert(i, w.clamp(1.0, 10_000.0) as f32);
            }
        }
        let sort = t
            .get("sort")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(50)
            .filter_map(|e| {
                Some((
                    idx(e)?,
                    e.get("descending").and_then(Value::as_bool) == Some(true),
                ))
            })
            .collect();
        let mut align = HashMap::new();
        for e in f
            .raw
            .get("column_styles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(200)
        {
            if let (Some(i), Some(a)) = (idx(e), e.get("align").and_then(Align::of)) {
                align.insert(i, a);
            }
        }
        let default_width = (t.get("auto_width").and_then(Value::as_bool) == Some(false))
            .then(|| num("default_width", 1.0, 10_000.0))
            .flatten();
        Layout {
            row_padding: num("row_padding", 0.0, 40.0),
            style: TableStyle::of(t),
            align,
            default_width,
            font_pt: num("font_size", 6.0, 40.0),
            header_pt: num("header_font_size", 6.0, 40.0),
            widths,
            sort,
            head_hits: t.get("head_hits").and_then(Value::as_bool) == Some(true),
            rows: None,
            first: 0,
            offset: 0,
            further: false,
            over: false,
            first_col: 0,
            value_cols: Vec::new(),
            row_menu: Arc::default(),
            row_heads: Arc::default(),
            cell_hits: Arc::default(),
            kept: None,
            window: None,
        }
    }
}

/// Text line height of a Segoe UI `px` font in a Desktop 2.158 grid cell (19 px at 14 px).
fn grid_line(px: f32) -> f32 {
    (px * 1.36).round()
}

/// Room for the vertical scrollbar of a themed grid whose rows overflow (Desktop 2.158).
const SCROLL_W: f32 = 19.0;
/// Scrollbar thumbs (Desktop 2.158): 8 px pills in #AFAEAD along the body's right and bottom
/// edges, their track 1.5 px in from the start and 2.5 px from the end, never shorter than
/// their width; the length is the visible share of the content.
const THUMB_W: f32 = 8.0;
const THUMB_COLOR: Rgb = Rgb(0xaf, 0xae, 0xad);
/// A matrix's stepped-layout indentation per level (Desktop 2.158: 10 px at any font size,
/// `oracle-gen expand`).
const STEP_INDENT: f32 = 10.0;
/// Extra header height that holds the sort arrow.
const SORT_ROOM: f32 = 8.0;

/// Most body rows of a table the reader scrolls through (the snapshot's rows of a visual,
/// `SnapshotLimits::data_rows_per_visual`, are 1,000).
const MAX_GRID_ROWS: usize = 1000;

/// A grid's text sizes (px), cell padding and header weight.
struct Metrics {
    px: f32,
    hpx: f32,
    pad: f32,
    head_weight: u16,
}

impl Metrics {
    fn of(ctx: &Ctx<'_>, lay: &Layout) -> Metrics {
        let classic = ctx.classic;
        let fluent = ctx.fluent2 && !classic;
        let px = lay.font_pt.map_or(ctx.px, |p| p * crate::data::PT);
        // the header keeps its own size (a visual's value font size does not change it)
        let hpx = lay.header_pt.map_or(ctx.px, |p| p * crate::data::PT);
        let pad = if classic {
            px * 0.5625
        } else if fluent {
            5.5
        } else {
            px * 0.45
        };
        let head_weight = match lay.style.header.bold {
            Some(true) => 700,
            Some(false) => 400,
            _ if classic => 400,
            _ => 600,
        };
        Metrics {
            px,
            hpx,
            pad,
            head_weight,
        }
    }
}

/// Each grid column's natural width: the widest text of its header, its one-column label of the
/// column-group rows, the rows of `sample`, its cells `later` ([`longest_cells`]) and the total
/// row, plus padding.
fn natural_widths(
    ctx: &Ctx<'_>,
    lay: &Layout,
    heads: &[Head],
    sample: &[&Vec<Cell>],
    later: &[Vec<&Cell>],
    total: Option<&[Cell]>,
    top: &[Vec<(String, usize, bool)>],
) -> Vec<f32> {
    let Metrics {
        px,
        hpx,
        pad,
        head_weight,
    } = Metrics::of(ctx, lay);
    let (f_norm, f_bold) = (font(ctx, px), font(ctx, px).weight(700));
    let f_head = font(ctx, hpx);
    let (h_norm, h_bold) = (f_head.clone().weight(head_weight), f_head.weight(700));
    // a one-column label of the column-group rows (the column field's name), by its column
    let mut top_w = vec![0.0f32; heads.len()];
    for top_row in top {
        let mut at = 0usize;
        for (t, span, bold) in top_row {
            if *span <= 1
                && let Some(m) = top_w.get_mut(at)
            {
                let f = if *bold { &h_bold } else { &h_norm };
                *m = m.max(ctx.fonts.measure(f, t).min(hpx * 16.0));
            }
            at = at.saturating_add((*span).max(1));
        }
    }
    heads
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let hf = if h.bold { &h_bold } else { &h_norm };
            let mut m = ctx
                .fonts
                .measure(hf, &h.t)
                .min(hpx * 16.0)
                .max(top_w.get(i).copied().unwrap_or(0.0));
            // the total row is drawn bold
            let cells = sample
                .iter()
                .filter_map(|r| r.get(i))
                .chain(later.get(i).into_iter().flatten().copied())
                .map(|c| (c, c.bold))
                .chain(total.and_then(|t| t.get(i)).map(|c| (c, true)));
            for (c, bold) in cells {
                let f = if bold { &f_bold } else { &f_norm };
                let icon = if c.icon.is_some() { px * 1.3 } else { 0.0 };
                let icon = icon + if c.btn.is_some() { px * 1.3 } else { 0.0 };
                let tw = if c.t.is_empty() {
                    0.0
                } else {
                    ctx.fonts.measure(f, &c.t)
                };
                m = m.max(tw + icon + c.ind as f32 * STEP_INDENT);
                if c.spark.is_some() {
                    m = m.max(px * SPARK_W);
                }
                if let Some(img) = &c.img {
                    m = m.max(image_size(img).0);
                }
            }
            // +1 px: rounding must not turn the widest text into an ellipsis
            m.min(px * 30.0) + pad * 2.0 + 1.0
        })
        .collect()
}

/// The first rows of a grid, whose cells give its columns their natural width.
const WIDTH_ROWS: usize = 201;
/// Cells of a column past [`WIDTH_ROWS`] measured too, the ones with the most characters.
const WIDTH_LONGEST: usize = 8;

/// The cells of each of `n` columns that have the most characters among the rows of `body` past the
/// first [`WIDTH_ROWS`]: a reader who scrolls to them must not find them cut (G556).
fn longest_cells(body: &[Vec<Cell>], n: usize) -> Vec<Vec<&Cell>> {
    let of = |i: usize| {
        let mut found: Vec<(usize, &Cell)> = Vec::new();
        for c in body.iter().skip(WIDTH_ROWS).filter_map(|r| r.get(i)) {
            let len = c.t.chars().count();
            if found.len() < WIDTH_LONGEST || found.last().is_some_and(|l| len > l.0) {
                let at = found.partition_point(|x| x.0 >= len);
                found.insert(at, (len, c));
                found.truncate(WIDTH_LONGEST);
            }
        }
        found.into_iter().map(|x| x.1).collect()
    };
    (0..n).map(of).collect()
}

/// The grid columns a wide matrix builds the cells of (#35), from its columns' widths `w`: the
/// row headers, the columns from the reader's column `first` (or the next one, when the row
/// headers stay in place) through the visual's width `view`, and the last columns, which fit the
/// width and end the scroll range. A little more than the grid shows: the vertical scroll bar
/// and the frozen row headers only take width from the view.
fn window_cols(w: &[f32], view: f32, first: usize) -> Vec<usize> {
    let n = w.len();
    let x: Vec<f32> = w
        .iter()
        .scan(0.0f32, |acc, w| {
            let x = *acc;
            *acc += w;
            Some(x)
        })
        .collect();
    let table_w: f32 = w.iter().sum();
    let at = |i: usize| x.get(i).copied().unwrap_or(table_w);
    // the first of the last columns: those from it fit the width
    let last = (1..n)
        .find(|i| table_w - at(*i) <= view + 0.5)
        .unwrap_or(n.saturating_sub(1));
    let from = first.min(last);
    let right = at(from.saturating_add(1)) + view;
    let to = (from..n).find(|i| at(*i) >= right).unwrap_or(n);
    std::iter::once(0)
        .chain((from.max(1)..to).filter(|i| *i < last))
        .chain(last.max(1)..n)
        .collect()
}

/// A scrollbar thumb along a `len` long edge showing `view` of `content`.
fn thumb_len(len: f32, view: f32, content: f32) -> f32 {
    let track = (len - 4.0).max(THUMB_W);
    (track * (view / content.max(1.0))).clamp(THUMB_W.min(track), track)
}

/// A table's rows as data points (the viewer's `rowHit`), asked for those drawn: a body row's grouping
/// columns and its tooltip; `None`: the row is not clickable.
pub type RowHits<'a> = dyn Fn(usize) -> Option<(crate::hits::Point, Vec<(String, String)>)> + 'a;

/// Draws the grid: column widths from the content (like the viewer) or the visual's
/// `columnWidth`, header row(s), the rows that fit and the total row. Rows that overflow are
/// Desktop's: the row cut by the bottom is drawn clipped, the total row stays at the bottom and
/// a scrollbar thumb shows the overflow; columns wider than the visual keep their width, are
/// cut at its right edge and get a horizontal scrollbar. `top` are a matrix's column-group
/// header rows (text, column span, bold).
#[allow(clippy::too_many_arguments)]
pub fn grid_table(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: Bx,
    heads: &[Head],
    body: &[Vec<Cell>],
    total: Option<&[Cell]>,
    top: &[Vec<(String, usize, bool)>],
    row_header: bool,
    lay: &Layout,
    row_hit: &RowHits<'_>,
) {
    // Desktop 2.158: a report without a theme gets compact tables (columns sized to their
    // content, accent rules); themed reports get taller rows, a shaded header and banded rows
    let classic = ctx.classic;
    // Fluent 2 (Power BI Desktop 2.160.1233.0, docs/dev/render.md "Line shapes, tables and slicers under Fluent 2"):
    // rows of the
    // text's line and 4 px above and below, a header with 14 px below its text and a rule under
    // it, a total row 1 px taller under a rule, columns at their natural width
    let fluent = ctx.fluent2 && !classic;
    // classic grids write in #333333 (Desktop 2.158), unless the theme sets `foreground`
    let fg = ctx.classic_ink(ctx.classes.fg, Rgb(0x33, 0x33, 0x33), ctx.fg);
    let Metrics {
        px,
        hpx,
        pad,
        head_weight,
    } = Metrics::of(ctx, lay);
    // classic headers always hold the sort arrow's room; themed ones when sorted
    let sorted = !lay.sort.is_empty() && (classic || lay.row_padding.is_some());
    let arrow_room = sorted || classic;
    // themed rows end with a 1 px rule
    let rule_px = if classic { 0.0 } else { 1.0 };
    // classic: 8 pt text in 17 px rows (matrices 16 px), 6 px cell padding (Desktop 2.158)
    let row_h = match lay.row_padding {
        Some(p) => grid_line(px) + 2.0 * p + rule_px,
        None if classic && row_header => (px * 1.5).round(),
        None if classic => (px * 1.6).round(),
        None if fluent => grid_line(px) + 8.0,
        None => (px * 2.3).round(),
    };
    // rows holding images grow to the image height
    let images = body
        .iter()
        .take(201)
        .map(Vec::as_slice)
        .chain(total)
        .any(|r| r.iter().any(|c| c.img.is_some()));
    // a text row's height: the text of a row grown for images stays at its top (Desktop 2.160)
    let line_h = row_h;
    let row_h = if images { row_h.max(IMAGE_ROW_H) } else { row_h };
    let head_h = match lay.row_padding {
        Some(p) => grid_line(hpx) + 2.0 * p + rule_px + if arrow_room { SORT_ROOM } else { 0.0 },
        None if classic => ((hpx * 1.6).round() * 1.4).round(),
        None if fluent => grid_line(hpx) + 18.0,
        None => (hpx * 2.6).round(),
    };
    let tops = row_h * top.len() as f32;
    let total_row_h = if fluent { row_h + 1.0 } else { row_h };
    let total_h = if total.is_some() { total_row_h } else { 0.0 };
    let f_norm = font(ctx, px);
    let f_head = font(ctx, hpx);
    // the report's (or its theme's) styles over the look's defaults
    let st = &lay.style;
    let head_fg = st.header.color.unwrap_or(fg);
    let total_fg = st.total.color.unwrap_or(fg);
    let total_weight = if st.total.bold == Some(false) { 400 } else { 700 };
    // a column's alignment: its column formatting, else numbers right and text left. A turned table
    // draws its start at the right: numbers stay there, digits being read from left to right in every
    // script, so that units are under units
    let turned = cv.turned();
    let align_of = |i: usize, num: bool| {
        lay.align
            .get(&i)
            .copied()
            .unwrap_or(if num && !turned { Align::Right } else { Align::Left })
    };
    // fixed widths: the visual's own, then the default width when auto-size is off
    let mut fixed = lay.widths.clone();
    if let Some(dw) = lay.default_width {
        for i in 0..heads.len() {
            fixed.entry(i).or_insert(dw);
        }
    }
    // natural widths: the widest text of each column (header, rows, total), plus padding; a
    // wide matrix's window gives every column's (#35)
    let natural: Vec<f32> = match &lay.window {
        Some(win) => (0..heads.len())
            .map(|i| win.widths.get(i).copied().unwrap_or(pad * 2.0 + 1.0))
            .collect(),
        None => {
            let measure = || {
                let sample: Vec<&Vec<Cell>> = body.iter().take(WIDTH_ROWS).collect();
                // files and exports show the first rows, and are as wide as those ask
                let later = if ctx.ix.on() || lay.first > 0 || lay.offset > 0 {
                    longest_cells(body, heads.len())
                } else {
                    Vec::new()
                };
                natural_widths(ctx, lay, heads, &sample, &later, total, top)
            };
            match &lay.kept {
                Some(kept) => kept.widths.get_or_init(measure).clone(),
                None => measure(),
            }
        }
    };
    // the grid column of each of a row's cells: every column, or a wide matrix's window
    let drawn: Vec<usize> = match &lay.window {
        Some(win) => win.cols.clone(),
        None => (0..heads.len()).collect(),
    };
    let sum: f32 = natural.iter().sum::<f32>().max(1.0);
    let set_w: f32 = natural
        .iter()
        .enumerate()
        .map(|(i, w)| fixed.get(&i).copied().unwrap_or(*w))
        .sum();
    // columns wider than the visual scroll sideways (Desktop keeps their widths)
    let content_w = if fixed.is_empty() { sum } else { set_w };
    let hscroll = content_w > b.w + 0.5;
    // the rows' room, under a horizontal scrollbar's strip
    let grid_h = if hscroll { (b.h - THUMB_W).max(0.0) } else { b.h };
    let room = (grid_h - head_h - tops - total_h).max(0.0);
    let fit_n = clampf((room / row_h).floor(), 0.0, 200.0) as usize;
    // the body's rows in the whole grid: from `offset` (a window of a table's rows, #35)
    let held = lay.offset.saturating_add(body.len());
    let n_rows = lay.rows.unwrap_or(held).max(held);
    // every body row built, for a copy of cells over rows not drawn (G190)
    if ctx.ix.on() {
        let copy = || {
            let of = |r: &Vec<Cell>| {
                let cells = drawn.iter().zip(r);
                cells.map(|(i, c)| (*i, c.t.clone(), c.value.clone())).collect()
            };
            Arc::new(body.iter().map(of).collect())
        };
        ctx.ix.grid(crate::hits::GridRows {
            visual: String::new(),
            offset: lay.offset,
            total: n_rows,
            heads: heads.iter().map(|h| h.t.clone()).collect(),
            rows: match &lay.kept {
                Some(kept) => Arc::clone(kept.copy.get_or_init(copy)),
                None => copy(),
            },
        });
    }
    // Desktop's way: the rows that start inside the body (the last one cut), then a scrollbar
    let scrolls = n_rows > fit_n && (classic || fluent || lay.row_padding.is_some());
    let shown_n = if scrolls {
        clampf((room / row_h).ceil(), 0.0, 201.0) as usize
    } else {
        fit_n
    };
    // the scroll range: the rows given, or every row when the app reads them as they come
    let range = if lay.further { n_rows } else { held };
    // the reader's scroll position (#35), in the whole grid: the last row of the range ends the
    // body at most
    let first_all = if scrolls {
        crate::hits::ScrollView::first_of(lay.first, range, fit_n)
    } else {
        0
    };
    // the body's rows from it: rows above the window not given yet leave blank rows on top
    let gap = lay.offset.saturating_sub(first_all).min(shown_n);
    let first = first_all.saturating_sub(lay.offset).min(body.len());
    let rows: Vec<&Vec<Cell>> = body
        .iter()
        .skip(first)
        .take(shown_n.saturating_sub(gap))
        .collect();
    let full_w = b.w;
    // the grid's visible width: left of the vertical scrollbar
    let view_w = if scrolls {
        (b.w - if classic || fluent { THUMB_W } else { SCROLL_W }).max(1.0)
    } else {
        b.w
    };
    // the vertical thumb: its length the visible share of the rows, its place the rows above
    let thumb = scrolls.then(|| {
        let all = (n_rows as f32 * row_h).max(1.0);
        let len = thumb_len(grid_h, room, all);
        let track = (grid_h - 4.0).max(THUMB_W);
        (
            1.5 + crate::hits::ScrollView::thumb_at(track, len, first_all, n_rows, fit_n),
            len,
        )
    });
    // where the app lays the scrollbar (behind the rows' own regions): the rows given are the
    // scroll range, or every row when the app reads them as the reader scrolls
    if let Some(thumb) = thumb {
        let v = crate::hits::ScrollView {
            unit: "rows",
            across: false,
            second: false,
            first: first_all,
            shown: fit_n,
            count: range,
            all: n_rows,
            step: row_h,
            per: 1,
            bar: (view_w, 0.0, full_w - view_w, grid_h),
            thumb,
            track: (1.5, (grid_h - 4.0).max(THUMB_W)),
        };
        crate::hits::scroll_view(cv, ctx, (0.0, 0.0, full_w, grid_h), v);
    }
    // themed tables grow to the visual's width; classic ones keep their natural width; the
    // visual's own column widths are kept as set
    let k = if !hscroll && !classic && !fluent {
        view_w / sum
    } else {
        1.0
    };
    let col_w: Vec<f32> = if fixed.is_empty() {
        natural.iter().map(|w| w * k).collect()
    } else {
        natural
            .iter()
            .enumerate()
            .map(|(i, w)| fixed.get(&i).copied().unwrap_or(*w))
            .collect()
    };
    let table_w: f32 = col_w.iter().sum();
    let col_x: Vec<f32> = col_w
        .iter()
        .scan(0.0f32, |acc, w| {
            let x = *acc;
            *acc += w;
            Some(x)
        })
        .collect();
    // the reader's first column (#35): whole columns from it, the last ones ending the grid; the
    // columns before it lie left of the grid. A matrix's row headers stay in place while its
    // values scroll, when they take at most half the grid's width (BIcraft's choice; else they
    // scroll with the values)
    let n_cols = col_x.len();
    let frozen = hscroll && row_header && n_cols > 1 && col_w.first().is_some_and(|w| *w <= view_w / 2.0);
    // the first column that scrolls, and the frozen columns' width
    let lead = usize::from(frozen);
    let freeze_w = if frozen {
        col_w.first().copied().unwrap_or(0.0)
    } else {
        0.0
    };
    // the last first column: the columns from it fit right of the frozen ones, else the last
    // column alone
    let last_col = (lead..n_cols)
        .find(|i| {
            col_x
                .get(*i)
                .is_some_and(|x| table_w - x <= view_w - freeze_w + 0.5)
        })
        .unwrap_or(n_cols.saturating_sub(1));
    // the reader's position counts the columns that scroll
    let first_col = if hscroll {
        lay.first_col.saturating_add(lead).min(last_col)
    } else {
        0
    };
    // the first column shown starts right of the frozen ones; the columns scrolled out end left
    // of the grid (left of the frozen ones too)
    let shift = col_x.get(first_col).copied().unwrap_or(0.0) - freeze_w;
    let col_x: Vec<f32> = col_x
        .iter()
        .enumerate()
        .map(|(i, x)| match i {
            _ if i < lead => *x,
            _ if i < first_col => x - shift - freeze_w,
            _ => x - shift,
        })
        .collect();
    // a column shows when part of it lies in the grid
    let in_view = |x: f32, w: f32| x <= view_w && x + w > 0.0;
    // a cell as its hit records it (G190): its row in the whole grid (`None`: a header), its
    // grid column, its text and its column's header
    let grid_cell = |row: Option<usize>, i: usize, text: &str| crate::hits::GridCell {
        row,
        col: i,
        text: text.to_string(),
        value: None,
        head: heads.get(i).map(|h| h.t.clone()).unwrap_or_default(),
        rows: n_rows,
    };
    // the horizontal thumb: its length the visible share of the columns, its place the columns
    // left of the grid (the frozen columns apart)
    let scrolling = n_cols.saturating_sub(lead);
    let hthumb = hscroll.then(|| {
        let len = thumb_len(b.w, view_w - freeze_w, table_w - freeze_w);
        let track = (b.w - 4.0).max(THUMB_W);
        let shown = n_cols.saturating_sub(last_col);
        (
            1.5 + crate::hits::ScrollView::thumb_at(
                track,
                len,
                first_col.saturating_sub(lead),
                scrolling,
                shown,
            ),
            len,
        )
    });
    if let Some(thumb) = hthumb {
        let v = crate::hits::ScrollView {
            unit: "columns",
            across: true,
            second: true,
            first: first_col.saturating_sub(lead),
            shown: n_cols.saturating_sub(last_col).max(1),
            count: scrolling,
            all: scrolling,
            step: (table_w - freeze_w) / scrolling.max(1) as f32,
            per: 1,
            bar: (0.0, grid_h, b.w, b.h - grid_h),
            thumb,
            track: (1.5, (b.w - 4.0).max(THUMB_W)),
        };
        crate::hits::scroll_view(cv, ctx, (0.0, 0.0, b.w, b.h), v);
    }
    let draw_cell = |cv: &mut Canvas,
                     c: &Cell,
                     i: usize,
                     y: f32,
                     h: f32,
                     base: &crate::fonts::Font,
                     weight: u16,
                     color: Rgb,
                     al: Align| {
        let (x, w) = (
            col_x.get(i).copied().unwrap_or(0.0),
            col_w.get(i).copied().unwrap_or(0.0),
        );
        if !in_view(x, w) {
            return;
        }
        if let Some(bg) = c.bg {
            // whole pixels: neighbouring fills meet without a pale seam
            let (x0, x1) = (x.round(), (x + w).round());
            cv.rect(x0, y, x1 - x0, h, bg, 1.0);
        }
        if let Some((from, to, bc)) = c.bar {
            cv.rect(x + w * from, y, (w * (to - from)).max(0.0), h, bc, 1.0);
        }
        if let Some((at, ac)) = c.bar_axis {
            cv.rect((x + w * at).floor(), y, 1.0, h, ac, 1.0);
        }
        if let Some((ys, at, st)) = &c.spark {
            let b = spark_box(x, y, w, h, pad);
            draw_spark(cv, b, ys, at.as_deref(), st, ctx.color(0));
            return;
        }
        if let Some(img) = &c.img {
            // Desktop 2.160: the natural size, centred across the cell, at its top
            let (iw, ih) = image_size(img);
            let top = y + (px * 0.25).round();
            crate::draw_image(
                cv,
                &img.0,
                x + (w - iw) / 2.0,
                top,
                iw,
                ih,
                1.0,
                Some((x, y, w, h)),
            );
            return;
        }
        let fnt = base.clone().weight(if c.bold { weight.max(700) } else { weight });
        let mut left_pad = pad + c.ind as f32 * STEP_INDENT;
        let icon_sz = px;
        if let Some(open) = c.btn {
            expand_button(cv, x + left_pad, y + h / 2.0, px * 0.85, open, color);
            left_pad += px * 1.3;
        }
        let mut avail = w - left_pad - pad;
        let only = c.icon.as_ref().is_some_and(|i| i.1 == "only");
        if c.icon.is_some() && !only {
            avail -= icon_sz + px * 0.3;
        }
        let t = if only || c.bar_only {
            String::new()
        } else {
            ctx.fonts.fit(&fnt, &c.t, avail)
        };
        let tw = ctx.fonts.measure(&fnt, &t);
        let content_w = tw
            + if c.icon.is_some() {
                icon_sz + if only { 0.0 } else { px * 0.3 }
            } else {
                0.0
            };
        let mut cx = match al {
            Align::Right => x + w - pad - content_w,
            Align::Center => x + (w - content_w) / 2.0,
            Align::Left => x + left_pad,
        };
        let cy = y + if h >= IMAGE_ROW_H { line_h.min(h) } else { h } / 2.0;
        let after = c.icon.as_ref().is_some_and(|i| i.1 == "after");
        if let Some((name, _, _)) = &c.icon
            && !after
        {
            cell_icon(cv, name, cx, cy - icon_sz / 2.0, icon_sz);
            cx += icon_sz + if only { 0.0 } else { px * 0.3 };
        }
        if !t.is_empty() {
            let text = Text::new(&t, fnt, c.fg.unwrap_or(color))
                .base(Base::Central)
                .cut_from(&c.t)
                .underline(c.url.is_some());
            let to = c.url.as_deref().and_then(LinkTo::web);
            cv.link(to, (cx, cy - line_h / 2.0, tw, line_h), |cv| {
                cv.text(ctx.fonts, &text, cx, cy);
            });
            cx += tw + px * 0.3;
        }
        if let Some((name, _, _)) = &c.icon
            && after
        {
            cell_icon(cv, name, cx, cy - icon_sz / 2.0, icon_sz);
        }
    };
    // a grid cut at the vertical scrollbar, or scrolled sideways, is drawn apart, then composited
    let mut cut = if (view_w < b.w && table_w > view_w) || shift > 0.0 {
        cv.layer(0.0, 0.0, view_w, grid_h.max(1.0))
    } else {
        None
    };
    {
        let g: &mut Canvas = match cut.as_mut() {
            Some(c) => c,
            None => &mut *cv,
        };
        let rule = ctx.accent;
        let mut y = 0.0f32;
        // a table visual is a table of the PDF's structure: a header row, then the rows and the
        // total row shown. A matrix's cells also name their headers: its column-group headers
        // (spanning their columns), its value headers, and its row headers, each level's naming
        // the levels above it (the stepped layout puts them all in the first column)
        let matrix = row_header || !top.is_empty();
        let ncols = heads.len();
        let head_key = top.len().saturating_mul(ncols);
        let row_key = head_key.saturating_add(ncols);
        // the header cells over each column: the column-group cell covering it, then its header
        let mut col_keys: Vec<Vec<usize>> = vec![Vec::new(); ncols];
        if matrix {
            for (r, top_row) in top.iter().enumerate() {
                let mut at = 0usize;
                for (_, span, _) in top_row {
                    let end = at.saturating_add((*span).max(1));
                    for keys in col_keys.iter_mut().take(end).skip(at) {
                        keys.push(r.saturating_mul(ncols).saturating_add(at));
                    }
                    at = end;
                }
            }
            for (i, keys) in col_keys.iter_mut().enumerate() {
                keys.push(head_key.saturating_add(i));
            }
        }
        // a row's cell in grid column `i`: its row header (a matrix's first cell), headed by the
        // first column's header and the row headers above its level, then its data cells
        let row_tag = |i: usize, own: usize, above: &[usize]| -> Part {
            if !matrix {
                return Part::Cell(CellTag::default());
            }
            let mut headers = if i == 0 {
                vec![head_key]
            } else {
                col_keys.get(i).cloned().unwrap_or_default()
            };
            headers.extend_from_slice(above);
            if i == 0 {
                Part::HeadCell(CellTag {
                    row_scope: true,
                    key: Some(own),
                    headers,
                    ..CellTag::default()
                })
            } else {
                headers.push(own);
                Part::Cell(CellTag {
                    headers,
                    ..CellTag::default()
                })
            }
        };
        // the row headers open above the row being drawn: (level, key)
        let mut above: Vec<(usize, usize)> = Vec::new();
        let tag_row = |c: &Canvas, open: bool| {
            if open {
                c.begin_part(Part::Row);
            } else {
                c.end_part();
            }
        };
        let tag_cell = |c: &Canvas, part: Part| c.begin_part(part);
        let untag = |c: &Canvas| c.end_part();
        // which rows these are, when the grid has more
        let given = lay.offset.saturating_add(first);
        tag_cell(
            g,
            Part::Table(
                g.recording()
                    .then(|| crate::told::cut(ctx, given, rows.len(), n_rows, lay.over))
                    .flatten(),
            ),
        );
        match st.header.bg {
            Some(c) => g.rect(0.0, 0.0, table_w, tops + head_h, c, 1.0),
            None if !classic && !fluent => g.rect(0.0, 0.0, table_w, tops + head_h, ctx.band, 1.0),
            None => {}
        }
        for (r, top_row) in top.iter().enumerate() {
            let mut i = 0usize;
            tag_row(g, true);
            for (t, span, bold) in top_row {
                let span = (*span).max(1);
                // the first cell names the column field: it heads its row of column groups
                tag_cell(
                    g,
                    Part::HeadCell(CellTag {
                        row_scope: i == 0,
                        col_span: span,
                        key: Some(r.saturating_mul(ncols).saturating_add(i)),
                        ..CellTag::default()
                    }),
                );
                // a group scrolled partly out keeps its name in the part shown, right of the
                // frozen row headers; it ends where its last column ends
                let x = col_x.get(i).copied().unwrap_or(0.0);
                let last = i.saturating_add(span.saturating_sub(1));
                let end = match (col_x.get(last), col_w.get(last)) {
                    (Some(lx), Some(lw)) => lx + lw,
                    _ => x + col_w.iter().skip(i).take(span).sum::<f32>(),
                };
                let lo = if i < lead { 0.0 } else { freeze_w };
                let (x, w) = (x.max(lo), end - x.max(lo));
                let fnt = f_head.clone().weight(if *bold { 700 } else { head_weight });
                if in_view(x, w) {
                    let s = ctx.fonts.fit(&fnt, t, w - pad * 2.0);
                    g.text(
                        ctx.fonts,
                        &Text::new(&s, fnt, head_fg).base(Base::Central).cut_from(t),
                        x + pad,
                        y + row_h / 2.0,
                    );
                    // a column member's header: its right-click menu copies it (G190)
                    let shape = crate::hits::HitShape::Rect { x, y, w, h: row_h };
                    let cell = crate::hits::GridCell {
                        head: t.clone(),
                        ..grid_cell(None, i, t)
                    };
                    g.hit(
                        ctx.ix
                            .hit(shape, ctx.ix.menu("grid_head", Value::Null), Vec::new())
                            .map(|h| h.at_cell(cell)),
                    );
                }
                untag(g);
                i += span;
            }
            tag_row(g, false);
            y += row_h;
        }
        let text_h = if fluent {
            row_h
        } else {
            head_h - if arrow_room { SORT_ROOM } else { 0.0 }
        };
        tag_row(g, true);
        for (i, h) in heads.iter().enumerate() {
            // headers are left aligned (Desktop 2.158, classic and themed)
            let hw = if h.bold { 700 } else { head_weight };
            tag_cell(
                g,
                Part::HeadCell(CellTag {
                    key: matrix.then_some(head_key.saturating_add(i)),
                    ..CellTag::default()
                }),
            );
            let al = lay
                .align
                .get(&i)
                .copied()
                .or(st.header.align)
                .unwrap_or(Align::Left);
            draw_cell(
                g,
                &Cell::text(h.t.clone()),
                i,
                y,
                text_h,
                &f_head,
                hw,
                head_fg,
                al,
            );
            // a matrix's column header: its right-click menu copies it (G190)
            if (matrix || lay.head_hits)
                && let (Some(x), Some(w)) = (col_x.get(i).copied(), col_w.get(i).copied())
                && in_view(x, w)
                && w > 0.0
            {
                let shape = crate::hits::HitShape::Rect { x, y, w, h: head_h };
                g.hit(
                    ctx.ix
                        .hit(shape, ctx.ix.menu("grid_head", Value::Null), Vec::new())
                        .map(|hit| hit.at_cell(grid_cell(None, i, &h.t))),
                );
            }
            // the sort arrow under the header text (Desktop 2.158)
            if sorted
                && let Some((_, desc)) = lay.sort.iter().find(|(c, _)| *c == i)
                && col_x.get(i).is_some_and(|x| *x >= 0.0)
            {
                let x = col_x.get(i).copied().unwrap_or(0.0) + pad;
                let (y0, y1) = (y + text_h - 3.0, y + text_h + 2.0);
                let pts = if *desc {
                    [(x, y0), (x + 8.0, y0), (x + 4.0, y1)]
                } else {
                    [(x, y1), (x + 8.0, y1), (x + 4.0, y0)]
                };
                g.polygon(&pts, head_fg, 1.0);
            }
            untag(g);
        }
        tag_row(g, false);
        y += head_h;
        if classic {
            g.rect(0.0, y - 1.0, table_w, 1.0, rule, 1.0);
        } else if fluent {
            g.rect(0.0, y - 1.0, table_w, 1.0, head_fg, 1.0);
        }
        let body_top = y;
        // the body, clipped to its room when the rows overflow, and to the grid's visible width
        // (a wide matrix's table is wider than a canvas can be, #35)
        let mut clip = if scrolls {
            g.layer(0.0, body_top, table_w.min(view_w).max(1.0), room.max(1.0))
        } else {
            None
        };
        let mut ry = if clip.is_some() { 0.0 } else { y };
        // rows of the whole grid above the window and below it, not given yet (#35)
        if lay.further {
            let target: &mut Canvas = match clip.as_mut() {
                Some(c) => c,
                None => &mut *g,
            };
            let after = gap.saturating_add(rows.len());
            for k in (0..gap).chain(after..shown_n.min(n_rows.saturating_sub(first_all))) {
                let middle = ry + (k as f32 + 0.5) * row_h;
                for i in &drawn {
                    if let (Some(x), Some(w)) = (col_x.get(*i), col_w.get(*i)) {
                        crate::bodies::unread(target, ctx, x + pad, middle, (w - 2.0 * pad) * 0.6);
                    }
                }
            }
        }
        ry += gap as f32 * row_h;
        // the row headers open above the first row shown (rows scrolled out above it)
        for (k, r) in body.iter().enumerate().take(first) {
            let level = r.first().map_or(0, |c| c.ind);
            while above.last().is_some_and(|(l, _)| *l >= level) {
                above.pop();
            }
            above.push((level, row_key.saturating_add(k)));
        }
        for (k, r) in rows.iter().enumerate() {
            // the row's place in the body (its band, its regions)
            let k = first.saturating_add(k);
            let target: &mut Canvas = match clip.as_mut() {
                Some(c) => c,
                None => &mut *g,
            };
            // banded by the row's place in the whole grid
            let band = lay.offset.saturating_add(k) % 2;
            let (row_fg, row_bg) = if band == 0 { st.primary } else { st.secondary };
            match row_bg {
                Some(c) => target.rect(0.0, ry, table_w, row_h, c, 1.0),
                None if band == 1 => target.rect(0.0, ry, table_w, row_h, ctx.band, 1.0),
                None => {}
            }
            if row_header
                && let (Some(c), Some(x0), Some(w0)) = (st.row_headers.bg, col_x.first(), col_w.first())
            {
                target.rect(*x0, ry, *w0, row_h, c, 1.0);
            }
            let level = r.first().map_or(0, |c| c.ind);
            while above.last().is_some_and(|(l, _)| *l >= level) {
                above.pop();
            }
            let own = row_key.saturating_add(k);
            let parents: Vec<usize> = above.iter().map(|(_, key)| *key).collect();
            above.push((level, own));
            tag_row(target, true);
            for (n, i) in drawn.iter().copied().enumerate() {
                let Some(h) = heads.get(i) else {
                    continue;
                };
                let mut tag = row_tag(i, own, &parents);
                if let (Part::HeadCell(t) | Part::Cell(t), Some(c)) = (&mut tag, r.get(n))
                    && target.recording()
                    && (c.bar_only || c.icon.as_ref().is_some_and(|i| i.1 == "only"))
                {
                    t.said = Some(c.t.clone()).filter(|t| !t.is_empty());
                }
                tag_cell(target, tag);
                if let Some(c) = r.get(n) {
                    let color = if row_header && i == 0 {
                        st.row_headers.color.unwrap_or(fg)
                    } else {
                        row_fg.unwrap_or(fg)
                    };
                    let al = match st.row_headers.align {
                        Some(a) if row_header && i == 0 => a,
                        _ => align_of(i, h.num),
                    };
                    draw_cell(target, c, i, ry, row_h, &f_norm, 400, color, al);
                }
                untag(target);
            }
            tag_row(target, false);
            let own_hit = row_hit(k);
            if let Some((pt, tip)) = &own_hit {
                // a row the selection leaves out fades under a white veil
                if ctx.ix.selected(pt) == Some(false) {
                    target.rect(0.0, ry, table_w, row_h, Rgb::WHITE, 1.0 - crate::hits::DIM);
                }
                let shape = crate::hits::HitShape::Rect {
                    x: 0.0,
                    y: ry,
                    w: table_w,
                    h: row_h,
                };
                target.hit(ctx.ix.hit(shape, ctx.ix.select(pt), tip.clone()));
                // each cell, over the row's hit: the row, and the value clicked on a value cell
                // (See records follows it); its text for Copy value and the cell selection (G190)
                for (n, i) in drawn.iter().copied().enumerate() {
                    let (Some(x), Some(w)) = (col_x.get(i).copied(), col_w.get(i).copied()) else {
                        continue;
                    };
                    if in_view(x, w) && w > 0.0 {
                        let shape = crate::hits::HitShape::Rect {
                            x,
                            y: ry,
                            w,
                            h: row_h,
                        };
                        let action = match lay.value_cols.get(i).copied().flatten() {
                            Some(m) => ctx.ix.select_value(pt, Some(m)),
                            None => ctx.ix.select(pt),
                        };
                        let text = r.get(n).map_or("", |c| c.t.as_str());
                        let cell = crate::hits::GridCell {
                            value: r.get(n).and_then(|c| c.value.clone()),
                            ..grid_cell(Some(lay.offset.saturating_add(k)), i, text)
                        };
                        target.hit(ctx.ix.hit(shape, action, tip.clone()).map(|h| h.at_cell(cell)));
                    }
                }
            }
            // a sparkline's points: each one's X and value, over the row's own hit
            let action = own_hit
                .as_ref()
                .map_or(crate::hits::HitAction::None, |(pt, _)| ctx.ix.select(pt));
            for (c, i) in r.iter().zip(drawn.iter().copied()) {
                let (x, w) = (
                    col_x.get(i).copied().unwrap_or(0.0),
                    col_w.get(i).copied().unwrap_or(0.0),
                );
                if in_view(x, w) {
                    spark_hits(target, ctx, c, (x, ry, w, row_h), pad, &action);
                }
            }
            // a matrix's value cells: each one a point (a cell the selection leaves out fades
            // under the white veil, as a table row does)
            for (i, pt, tip, m) in lay.cell_hits.get(k).into_iter().flatten() {
                let (Some(x), Some(w)) = (col_x.get(*i).copied(), col_w.get(*i).copied()) else {
                    continue;
                };
                if !in_view(x, w) {
                    continue;
                }
                if ctx.ix.selected(pt) == Some(false) {
                    target.rect(x, ry, w, row_h, Rgb::WHITE, 1.0 - crate::hits::DIM);
                }
                let shape = crate::hits::HitShape::Rect {
                    x,
                    y: ry,
                    w,
                    h: row_h,
                };
                let shown = drawn.iter().position(|d| d == i).and_then(|n| r.get(n));
                let cell = crate::hits::GridCell {
                    value: shown.and_then(|c| c.value.clone()),
                    ..grid_cell(
                        Some(lay.offset.saturating_add(k)),
                        *i,
                        shown.map_or("", |c| c.t.as_str()),
                    )
                };
                target.hit(
                    ctx.ix
                        .hit(shape, ctx.ix.select_value(pt, *m), tip.clone())
                        .map(|h| h.at_cell(cell)),
                );
            }
            if let Some(Some((path, btn))) = lay.row_menu.get(k)
                && in_view(
                    col_x.first().copied().unwrap_or(0.0),
                    col_w.first().copied().unwrap_or(0.0),
                )
            {
                // the row header: its menu (expand, collapse, drill); then its +/- button on top
                let (x0, w0) = (
                    col_x.first().copied().unwrap_or(0.0),
                    col_w.first().copied().unwrap_or(0.0),
                );
                let shape = crate::hits::HitShape::Rect {
                    x: x0,
                    y: ry,
                    w: w0,
                    h: row_h,
                };
                // a click selects the member (its point; the selection fades the others), the
                // right click opens the menu
                let mut info = serde_json::json!({"path": path, "open": btn});
                let mut tip = Vec::new();
                if let Some(Some((pt, t))) = lay.row_heads.get(k) {
                    if ctx.ix.selected(pt) == Some(false) {
                        target.rect(x0, ry, w0, row_h, Rgb::WHITE, 1.0 - crate::hits::DIM);
                    }
                    if let crate::hits::HitAction::Send { action, .. } = ctx.ix.select(pt) {
                        info["select"] = Value::clone(&action);
                    }
                    tip = t.clone();
                }
                let text = r.first().map_or("", |c| c.t.as_str());
                let cell = crate::hits::GridCell {
                    value: r.first().and_then(|c| c.value.clone()),
                    ..grid_cell(Some(lay.offset.saturating_add(k)), 0, text)
                };
                target.hit(
                    ctx.ix
                        .hit(shape, ctx.ix.menu("matrix_row", info), tip)
                        .map(|h| h.at_cell(cell)),
                );
                if let Some(open) = btn {
                    let ind = r.first().map_or(0, |c| c.ind) as f32;
                    let bx = x0 + pad + ind * STEP_INDENT - px * 0.2;
                    let shape = crate::hits::HitShape::Rect {
                        x: bx,
                        y: ry,
                        w: px * 1.3,
                        h: row_h,
                    };
                    let (page, visual) = ctx.ix.page_visual();
                    let action = serde_json::json!({
                        "action": if *open { "matrix_collapse" } else { "matrix_expand" },
                        "page": page, "visual": visual, "path": path,
                    });
                    target.hit(ctx.ix.hit(shape, ctx.ix.plain(action), Vec::new()));
                }
            }
            ry += row_h;
        }
        match &clip {
            Some(c) => {
                g.draw(c, 0.0, body_top, 1.0);
                y = body_top + room;
            }
            None => y = ry,
        }
        if let Some(total) = total
            && (fit_n > 0 || scrolls)
        {
            if let Some(c) = st.total.bg {
                g.rect(0.0, y, table_w, total_row_h, c, 1.0);
            }
            if classic {
                g.rect(0.0, y, table_w, 1.0, rule, 1.0);
            } else if fluent {
                g.rect(0.0, y, table_w, 1.0, total_fg, 1.0);
            }
            let own = row_key.saturating_add(first).saturating_add(rows.len());
            tag_row(g, true);
            for (n, i) in drawn.iter().copied().enumerate() {
                let Some(h) = heads.get(i) else {
                    continue;
                };
                tag_cell(g, row_tag(i, own, &[]));
                if let Some(c) = total.get(n) {
                    // under the rule (Fluent 2: 5 px above the text, 4 below)
                    draw_cell(
                        g,
                        c,
                        i,
                        y + total_row_h - row_h,
                        row_h,
                        &f_norm,
                        total_weight,
                        total_fg,
                        align_of(i, h.num),
                    );
                    let (x, w) = (
                        col_x.get(i).copied().unwrap_or(0.0),
                        col_w.get(i).copied().unwrap_or(0.0),
                    );
                    if in_view(x, w) {
                        spark_hits(g, ctx, c, (x, y, w, row_h), pad, &crate::hits::HitAction::None);
                    }
                }
                untag(g);
            }
            tag_row(g, false);
            y += total_row_h;
        }
        untag(g);
        if row_header && let (Some(x0), Some(w0)) = (col_x.first(), col_w.first()) {
            g.rect(
                x0 + w0 - 1.0,
                body_top,
                1.0,
                y - body_top,
                if classic { rule } else { ctx.grid },
                1.0,
            );
        }
    }
    if let Some(c) = &cut {
        cv.draw(c, 0.0, 0.0, 1.0);
    }
    if let Some((thumb_y, len)) = thumb {
        cv.round_rect(
            full_w - THUMB_W,
            thumb_y,
            THUMB_W,
            len,
            THUMB_W / 2.0,
            Some((THUMB_COLOR, 1.0)),
            None,
        );
    }
    if let Some((thumb_x, len)) = hthumb {
        cv.round_rect(
            thumb_x,
            b.h - THUMB_W,
            len,
            THUMB_W,
            THUMB_W / 2.0,
            Some((THUMB_COLOR, 1.0)),
            None,
        );
    }
}

/// A matrix row header's +/- button (Desktop's "+/- icons"): a square of side `s` whose left
/// edge is at `x`, centred on `cy`; a minus when expanded, a plus when collapsed.
fn expand_button(cv: &mut Canvas, x: f32, cy: f32, s: f32, open: bool, color: Rgb) {
    let y = cy - s / 2.0;
    let line = (s / 9.0).max(1.0);
    cv.rect(x, y, s, line, color, 1.0);
    cv.rect(x, y + s - line, s, line, color, 1.0);
    cv.rect(x, y, line, s, color, 1.0);
    cv.rect(x + s - line, y, line, s, color, 1.0);
    let arm = s * 0.55;
    cv.rect(x + (s - arm) / 2.0, cy - line / 2.0, arm, line, color, 1.0);
    if !open {
        cv.rect(x + s / 2.0 - line / 2.0, cy - arm / 2.0, line, arm, color, 1.0);
    }
}

fn additive(c: &Col, ds: &Dataset) -> bool {
    !ds.truncated
        && if c.kind == "measure" {
            !fmt_parts(&c.fmt).pct
        } else {
            c.kind == "aggregation"
                && matches!(c.func.to_lowercase().as_str(), "sum" | "count" | "countnonnull")
        }
}

fn sum_col(rows: &[Vec<Value>], i: usize) -> f64 {
    rows.iter().filter_map(|r| r.get(i).and_then(amount)).sum()
}

/// What is written in the place of a total that was not computed.
pub(crate) fn not_computed(ctx: &Ctx<'_>) -> String {
    ctx.t("not_computed", "Not computed")
}

/// The total row under a table, as it is drawn: the engine's, else the sum of the rows where they add up to it, or
/// that it was not computed. `table` is the visual's `format.table`; `None`: no total row.
pub(crate) fn table_total(ds: &Dataset, table: &Value, ctx: &Ctx<'_>) -> Option<Vec<Cell>> {
    let rows = &ds.rows;
    // the visual's Totals switch (`total.totals`)
    if rows.len() < 2 || table.get("totals").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let first = |i: usize| {
        Cell::text(if i == 0 {
            ctx.t("total", "Total")
        } else {
            String::new()
        })
    };
    let cols = ds.cols.iter().enumerate();
    // the engine's total row (evaluated like Desktop's, not added up) when it has one
    if let Some(t) = ds.totals.as_ref().filter(|t| t.iter().any(|x| !x.is_null())) {
        return Some(
            cols.map(|(i, c)| match (t.get(i).filter(|x| !x.is_null()), &c.spark) {
                // the total row's sparkline (Desktop draws one there)
                (Some(x), Some(st)) => spark_cell(x, st, ctx),
                (Some(x), None) if c.image => image_cell(x),
                (Some(x), None) => Cell::text(fmt_cell(x, Some(&c.total_cf()), &ctx.loc, false)),
                (None, _) => first(i),
            })
            .collect(),
        );
    }
    let sums = |(i, c): (usize, &Col)| is_num_col(c, rows, i) && additive(c, ds) && !c.untotalled_at(0, 0);
    if !cols.clone().any(|(i, c)| c.untotalled_at(0, 0) || sums((i, c))) {
        return None;
    }
    Some(
        cols.map(|(i, c)| {
            if c.untotalled_at(0, 0) {
                Cell::text(not_computed(ctx))
            } else if sums((i, c)) {
                Cell::text(fmt_val(sum_col(rows, i), Some(&c.total_cf()), &ctx.loc, false))
            } else {
                first(i)
            }
        })
        .collect(),
    )
}

/// What the formatted rows of the data `mark` and their widths come from besides, as one mark ([`crate::kept_grid`]).
fn kept_key(mark: u64, own: impl std::fmt::Debug, lay: &Layout, f: &Fmt, ctx: &Ctx<'_>) -> u64 {
    // (a grid read past its first rows is as wide as those ask that come later)
    let reads = (
        ctx.ix.on(),
        ctx.ix.on() || lay.first > 0 || lay.offset > 0 || ctx.scrolled_to() > 0,
    );
    let styles: std::collections::BTreeMap<_, _> = f.col_styles.iter().collect();
    let look = (
        &ctx.font,
        ctx.px,
        (ctx.classic, ctx.fluent2),
        &ctx.loc,
        ctx.order,
        &ctx.colors,
    );
    let words = (ctx.t("total", "Total"), ctx.blank(), not_computed(ctx));
    crate::kept_grid::key(mark, &(own, reads, styles, &f.raw, &f.drill, look, words))
}

pub fn table_body(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    let cols: Vec<&Col> = ds.cols.iter().collect();
    let rows = &ds.rows;
    let is_n: Vec<bool> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| is_num_col(c, rows, i))
        .collect();
    let heads: Vec<Head> = cols
        .iter()
        .zip(&is_n)
        .map(|(c, n)| Head {
            t: c.name.clone(),
            num: *n,
            bold: false,
        })
        .collect();
    let format = |(k, r): (usize, &Vec<Value>)| -> Vec<Cell> {
        cols.iter()
            .enumerate()
            .map(|(i, c)| {
                if let Some(st) = &c.spark {
                    return spark_cell(r.get(i).unwrap_or(&Value::Null), st, ctx);
                }
                if c.image {
                    return image_cell(r.get(i).unwrap_or(&Value::Null));
                }
                let x = r.get(i).unwrap_or(&Value::Null);
                let t = fmt_cell(x, ds.cf(k, i).as_ref(), &ctx.loc, false);
                let mut cell = Cell::styled(t, ds.styles.get(&(k, i)), f.col_styles.get(&i));
                cell.value = Some(plain_cell(x, &ctx.loc));
                // an image URL icon goes before a text column's text only
                if is_n.get(i).copied().unwrap_or(false) && url_icon(&cell.icon) {
                    cell.icon = None;
                }
                cell
            })
            .collect()
    };
    let body = || -> Vec<Vec<Cell>> { rows.iter().take(MAX_GRID_ROWS).enumerate().map(format).collect() };
    let total = table_total(ds, f.raw.get("table").unwrap_or(&Value::Null), ctx);
    let n = cols.len();
    let mut lay = Layout::of(f, &|c| (c < n).then_some(c));
    lay.rows = ds.total_rows;
    lay.over = ds.over;
    lay.offset = ds.offset;
    lay.further = ctx.reads_further();
    lay.first = ctx.scrolled_to();
    lay.first_col = ctx.scrolled_across();
    let (own, kept);
    let body: &[Vec<Cell>] = match ds.mark {
        Some(mark) => {
            let key = kept_key(mark, (&ds.cols, &total), &lay, f, ctx);
            kept = ctx.fonts.grid(key, || Kept::new(body()));
            lay.kept = Some(Arc::clone(&kept));
            &kept.body
        }
        None => {
            own = body();
            &own
        }
    };
    // a row is a point: its grouping columns (the selected rows stay, the others fade)
    if ctx.ix.on() {
        lay.value_cols = cols
            .iter()
            .enumerate()
            .map(|(i, c)| (c.kind == "measure" || c.kind == "aggregation").then_some(i))
            .collect();
    }
    let row_hit = |k: usize| {
        let r = rows.get(k).filter(|_| ctx.ix.on())?;
        let pt: crate::hits::Point = cols
            .iter()
            .enumerate()
            .filter(|(_, c)| c.kind == "column")
            .map(|(i, _)| (i, r.get(i).cloned().unwrap_or(Value::Null)))
            .collect();
        let tip = cols
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let x = r.get(i).unwrap_or(&Value::Null);
                let format = ds.cf_in(r, i).unwrap_or_default();
                (c.name.clone(), crate::hits::cell_as(x, &format, ctx))
            })
            .collect();
        Some((pt, tip))
    };
    // Fluent 2: the grid under the visual's action buttons
    if ctx.fluent2 && !ctx.classic && !lay.head_hits {
        let top = action_band(cv, ctx, b, f, true);
        let rest = Bx {
            w: b.w,
            h: (b.h - top).max(0.0),
        };
        if let Some(mut g) = cv.layer(0.0, top, rest.w.max(1.0), rest.h.max(1.0)) {
            grid_table(
                &mut g,
                ctx,
                rest,
                &heads,
                body,
                total.as_deref(),
                &[],
                false,
                &lay,
                &row_hit,
            );
            cv.draw(&g, 0.0, top, 1.0);
        }
        return;
    }
    grid_table(
        cv,
        ctx,
        b,
        &heads,
        body,
        total.as_deref(),
        &[],
        false,
        &lay,
        &row_hit,
    );
}

/// The action buttons Power BI Desktop drew over a table or matrix visual in the Fluent 2 base
/// theme (docs/dev/render.md, "Line shapes, tables and slicers under Fluent 2"): at the right of a 40 px band, each
/// a 24 px button 8.7 px down (a 1 px #C7C7C7 outline, 4 px corners, a 16 px icon and 12 px
/// text, 8.7 px inside; filled with the theme's `background` class, as Learn ties button fills:
/// white in Fluent 2), 8 px apart: "Filter (n)", n the visual's own filters that hold a
/// condition (Desktop 2.160.1233.0 and 2.161.732.0), and on tables only, left of it, "Sort (n)",
/// n the fields the visual is sorted by (2.161.732.0). Right to left: the label and whether it is
/// the sort button.
fn action_buttons(ctx: &Ctx<'_>, f: &Fmt, table: bool) -> Vec<(String, bool)> {
    let lang = if ctx.ui_lang.is_empty() {
        &ctx.loc.tag
    } else {
        &ctx.ui_lang
    }
    .to_ascii_lowercase();
    let fr = lang.split(['-', '_']).next() == Some("fr");
    let filter = ctx.t("filter", if fr { "Filtrer" } else { "Filter" });
    let mut out = vec![(format!("{filter} ({})", f.filters), false)];
    if table {
        let sort = ctx.t("sort", if fr { "Trier" } else { "Sort" });
        out.push((format!("{sort} ({})", f.sorts), true));
    }
    out
}

/// Inside a button: the inset, the icon and the gap after it.
const BUTTON_INSET: f32 = 8.7;
const BUTTON_ICON: f32 = 16.0;
/// Between two buttons, and from the last one to the visual's right.
const BUTTON_GAP: f32 = 8.0;

/// The width the action buttons take at the band's right, gaps included: a title sharing the
/// band's line stops before it.
pub(crate) fn action_buttons_width(ctx: &Ctx<'_>, f: &Fmt, table: bool) -> f32 {
    let fnt = font(ctx, 12.0);
    action_buttons(ctx, f, table)
        .iter()
        .map(|(label, _)| {
            BUTTON_GAP + BUTTON_INSET + BUTTON_ICON + 4.0 + ctx.fonts.measure(&fnt, label) + BUTTON_INSET
        })
        .sum()
}

/// The vertical centre of the action buttons, under the visual's top padding: a title sharing the
/// band's line is centred on it.
pub(crate) const ACTION_BUTTON_CENTRE: f32 = 8.7 + 12.0;

/// Draws the action band (see [`action_buttons`]), then 16 px to the grid. Returns the grid's
/// top.
fn action_band(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, f: &Fmt, table: bool) -> f32 {
    const BAND: f32 = 40.0;
    const GAP: f32 = 16.0;
    let fnt = font(ctx, 12.0);
    let (by, bh) = (8.7f32, 24.0f32);
    let mut right = b.w - BUTTON_GAP;
    for (label, sort) in action_buttons(ctx, f, table) {
        let bw = BUTTON_INSET + BUTTON_ICON + 4.0 + ctx.fonts.measure(&fnt, &label) + BUTTON_INSET;
        let bx = right - bw;
        if bx <= 0.0 || by + bh >= b.h {
            break;
        }
        cv.round_rect(
            bx + 0.35,
            by + 0.35,
            bw - 0.7,
            bh - 0.7,
            4.0,
            Some((ctx.bg, 1.0)),
            Some((Rgb(0xC7, 0xC7, 0xC7), 0.7, None)),
        );
        let (ix, cy) = (bx + BUTTON_INSET, by + bh / 2.0);
        if sort {
            // the sort icon: an arrow down and an arrow up side by side
            for (x, down) in [(ix + 4.5, true), (ix + 11.5, false)] {
                cv.line(x, cy - 6.0, x, cy + 6.0, ctx.fg, 1.0, None);
                let tip = if down { cy + 6.0 } else { cy - 6.0 };
                let back = if down { tip - 3.0 } else { tip + 3.0 };
                cv.line(x - 3.0, back, x, tip, ctx.fg, 1.0, None);
                cv.line(x + 3.0, back, x, tip, ctx.fg, 1.0, None);
            }
        } else {
            // the filter icon: three lines, shorter downwards
            for (dy, half) in [(-4.0f32, 6.0f32), (0.0, 4.0), (4.0, 2.0)] {
                cv.rect(
                    ix + BUTTON_ICON / 2.0 - half,
                    cy + dy - 0.5,
                    half * 2.0,
                    1.0,
                    ctx.fg,
                    1.0,
                );
            }
        }
        cv.text(
            ctx.fonts,
            &Text::new(&label, fnt.clone(), ctx.fg).base(Base::Central),
            ix + BUTTON_ICON + 4.0,
            cy,
        );
        // the front end opens the visual's sort menu, or the Filters pane on it
        let shape = crate::hits::HitShape::Rect {
            x: bx,
            y: by,
            w: bw,
            h: bh,
        };
        let opens = ctx
            .ix
            .popup(if sort { "sort" } else { "filters" }, serde_json::Value::Null);
        cv.hit(ctx.ix.hit(shape, opens, Vec::new()));
        right = bx - BUTTON_GAP;
    }
    (BAND + GAP).min(b.h)
}

/// A matrix's `subTotals` options (`format.table`): row and column subtotals (on by default;
/// off also hides the grand total row / column, as Desktop 2.158) and row subtotals below
/// their members instead of on the member's own row.
#[derive(Debug, Clone)]
struct TotalsOpt {
    rows: bool,
    cols: bool,
    bottom: bool,
    /// Custom subtotal labels (`rowSubtotalsLabel`, `columnSubtotalsLabel`): every row /
    /// column subtotal and the grand total (Desktop 2.158).
    row_label: Option<String>,
    col_label: Option<String>,
}

impl TotalsOpt {
    fn of(f: &Fmt) -> TotalsOpt {
        TotalsOpt::of_table(f.raw.get("table").unwrap_or(&Value::Null))
    }

    /// The options of a visual's `format.table`.
    fn of_table(t: &Value) -> TotalsOpt {
        let label = |t: &Value, k: &str| {
            t.get(k)
                .and_then(Value::as_str)
                .map(|s| s.chars().take(200).collect::<String>())
        };
        TotalsOpt {
            rows: t.get("row_subtotals").and_then(Value::as_bool) != Some(false),
            cols: t.get("column_subtotals").and_then(Value::as_bool) != Some(false),
            bottom: t
                .get("row_subtotals_position")
                .and_then(Value::as_str)
                .is_some_and(|p| p.eq_ignore_ascii_case("bottom")),
            row_label: label(t, "row_subtotals_label"),
            col_label: label(t, "column_subtotals_label"),
        }
    }
}

/// Most row members of one level (and leaves) a matrix lays out: a window's (#35) and the
/// members above it.
const MAX_MATRIX_ROWS: usize = MAX_GRID_ROWS + MAX_MATRIX_LEVELS;
/// Most body rows a matrix lays out: the members, subtotals and leaves of the snapshot's 1,000
/// data rows, or of a window of its body rows read further (#35).
const MAX_BODY_ROWS: usize = 2 * MAX_GRID_ROWS;

/// Whether a matrix's row member at path `p` shows its children: the engine's expansion
/// (Desktop's `expansionStates`), else a uniform depth (`row_levels`).
pub(crate) fn row_open(
    exp: Option<&crate::data::Expansion>,
    row_levels: Option<usize>,
    nr: usize,
    p: &[Value],
) -> bool {
    match exp {
        Some(e) => e.expanded(p, nr),
        None => !p.is_empty() && p.len() < row_levels.unwrap_or(nr).clamp(usize::from(nr > 0), nr),
    }
}

/// Row member paths of each depth 1 to `nr` (the row fields `r_i` of `rows`): the engine's
/// order for the subtotal levels (`order`, by depth), else the rows', at most `cap` each.
pub(crate) fn member_levels(
    rows: &[&[Value]],
    order: &HashMap<usize, Vec<Vec<Value>>>,
    r_i: &[usize],
    cap: usize,
) -> Vec<Vec<Vec<Value>>> {
    let nr = r_i.len();
    (1..=nr)
        .map(|d| {
            let mut seen = std::collections::HashSet::new();
            let src: Vec<Vec<Value>> = match order.get(&d) {
                Some(o) if d < nr => o.clone(),
                _ => rows.iter().map(|r| prefix(r, r_i, d)).collect(),
            };
            src.into_iter()
                .filter(|p| seen.insert(path_key(p.iter())))
                .take(cap)
                .collect()
        })
        .collect()
}

/// How [`outline_of`] reads a member's path, whatever stands for it: its values, or their number.
struct Reading<'a, P, K> {
    /// How many members it has.
    depth: &'a dyn Fn(&P) -> usize,
    /// What tells it apart among the paths of its depth.
    key: &'a dyn Fn(&P) -> K,
    /// The key of the path above it.
    above: &'a dyn Fn(&P) -> K,
    /// Whether it shows its children.
    open: &'a dyn Fn(&P) -> bool,
}

/// How many column members past [`MAX_MATRIX_COLUMNS`] a matrix of `ds` leaves out, at its first
/// level or, expanded, at its last.
pub(crate) fn columns_left(ds: &Dataset) -> usize {
    let cols: Vec<usize> = (0..ds.cols.len())
        .filter(|i| ds.cols.get(*i).is_some_and(|c| c.rc == Rc::Col))
        .take(MAX_MATRIX_LEVELS)
        .collect();
    let totals = ds.subtotals.iter().filter(|l| l.rows == 0 && l.cols > 0);
    let totals: Vec<&Vec<Value>> = totals.flat_map(|l| l.data.iter()).collect();
    let members = |d: usize| {
        let all: std::collections::HashSet<String> = ds
            .rows
            .iter()
            .chain(totals.iter().copied())
            .map(|r| path_key(prefix(r, &cols, d).iter()))
            .collect();
        all.len().saturating_sub(MAX_MATRIX_COLUMNS)
    };
    match (cols.len(), members(1.min(cols.len()))) {
        (0, _) => 0,
        (1, n) => n,
        (_, n) if n > 0 || ds.col_exp.is_none() => n,
        (d, _) => members(d),
    }
}

/// A matrix's body rows, depth-first over its row members `levels`: a member's row (with its
/// subtotal on top, Desktop's default), its children when `open`, then its subtotal row when
/// `closing` (subtotals at the bottom); at most `cap` rows.
pub(crate) fn outline(
    levels: &[Vec<Vec<Value>>],
    open: &dyn Fn(&[Value]) -> bool,
    closing: &dyn Fn(usize) -> bool,
    cap: usize,
) -> Vec<(Vec<Value>, RowKind)> {
    let read = Reading {
        depth: &Vec::len,
        key: &|p: &Vec<Value>| path_key(p.iter()),
        above: &|p| path_key(p.iter().take(p.len().saturating_sub(1))),
        open: &|p| open(p),
    };
    outline_of(levels, &read, closing, cap)
}

/// [`outline`] of paths read by `read`.
fn outline_of<P: Clone, K: std::hash::Hash + Eq>(
    levels: &[Vec<P>],
    read: &Reading<'_, P, K>,
    closing: &dyn Fn(usize) -> bool,
    cap: usize,
) -> Vec<(P, RowKind)> {
    let mut items: Vec<(P, RowKind)> = Vec::new();
    // each level's members by the member above them, numbered once the level is first opened
    let mut under: HashMap<usize, HashMap<K, Vec<&P>>> = HashMap::new();
    let mut stack: Vec<(P, bool)> = levels
        .first()
        .into_iter()
        .flatten()
        .rev()
        .map(|p| (p.clone(), false))
        .collect();
    while let Some((p, is_closing)) = stack.pop() {
        if items.len() >= cap {
            break;
        }
        if is_closing {
            items.push((p, RowKind::Closing));
            continue;
        }
        if !(read.open)(&p) {
            items.push((p, RowKind::Shut));
            continue;
        }
        let depth = (read.depth)(&p);
        if closing(depth) {
            stack.push((p.clone(), true));
        }
        let kids = under.entry(depth).or_insert_with(|| {
            let mut by: HashMap<K, Vec<&P>> = HashMap::new();
            for c in levels.get(depth).into_iter().flatten() {
                by.entry((read.above)(c)).or_default().push(c);
            }
            by
        });
        for k in kids.get(&(read.key)(&p)).into_iter().flatten().rev() {
            stack.push(((*k).clone(), false));
        }
        items.push((p, RowKind::Open));
    }
    items
}

/// The body rows of a matrix's whole result, whose data is `d` (the engine's `data`: `row_levels`,
/// `row_expansion`, `row_level_totals`), under the visual's `format.table` (subtotals on or off, at
/// the bottom or on top): each row's member path, its depth and its kind, in the order the matrix
/// draws them. The paths are numbered: `members`, by depth, each member's in order; `above`, the
/// path above one; `values`, its members' values. The engine cuts a window of a matrix's body
/// rows from them (`visual.rows`, #35); the renderer draws the same rows from the window's data.
pub fn matrix_outline(
    d: &Value,
    members: &[Vec<u32>],
    above: &dyn Fn(u32) -> u32,
    values: &dyn Fn(u32) -> Vec<Value>,
    table: &Value,
) -> Vec<(u32, usize, RowKind)> {
    let nr = members.len();
    let exp = crate::data::expansion(d.get("row_expansion").unwrap_or(&Value::Null));
    let row_levels = d
        .get("row_levels")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok());
    let opt = TotalsOpt::of_table(table);
    let per_level = crate::data::level_totals(d.get("row_level_totals").unwrap_or(&Value::Null));
    let closing = |l: usize| opt.bottom && opt.rows && per_level.get(l).is_none_or(|x| x.show);
    let levels: Vec<Vec<(u32, usize)>> = members
        .iter()
        .zip(1..)
        .map(|(m, depth)| m.iter().map(|p| (*p, depth)).collect())
        .collect();
    let read = Reading {
        depth: &|p: &(u32, usize)| p.1,
        key: &|p| p.0,
        above: &|p| above(p.0),
        // (the deepest members have no children)
        open: &|p| p.1 < nr && row_open(exp.as_ref(), row_levels, nr, &values(p.0)),
    };
    outline_of(&levels, &read, &closing, usize::MAX)
        .into_iter()
        .map(|((p, depth), kind)| (p, depth, kind))
        .collect()
}

/// The key of a member path: its values' keys, joined.
pub(crate) fn path_key<'a>(vals: impl Iterator<Item = &'a Value>) -> String {
    let mut key = String::new();
    for (i, x) in vals.enumerate() {
        if i > 0 {
            key.push('\u{1}');
        }
        put_key(&mut key, x);
    }
    key
}

/// The row of the data a matrix's values were read in: a leaf row, or a subtotal level's (the
/// level, its row).
#[derive(Debug, Clone, Copy)]
enum Place {
    Leaf(usize),
    Level(usize, usize),
}

/// A row of a [`Cube`].
pub(crate) struct CubeRow<'a> {
    pub(crate) cells: Cow<'a, [Value]>,
    /// Where they were read; `None`: added up here.
    at: Option<Place>,
}

impl CubeRow<'_> {
    /// The format of its value in column `c`.
    pub(crate) fn cf(&self, ds: &Dataset, c: usize) -> Option<crate::fmt::ColFmt> {
        let col = ds.cols.get(c)?;
        Some(match self.at {
            Some(Place::Leaf(k)) => col.cf_as(ds.fmts.get(k, c)),
            Some(Place::Level(n, k)) => col.cf_as(ds.subtotals.get(n).and_then(|l| l.fmts.get(k, c))),
            None => col.cf(),
        })
    }
}

/// Every (row depth, column depth) level of a matrix, keyed by member path: the leaf rows
/// (with their index, for conditional formatting), the engine's subtotal levels, and sums of
/// the additive values for the levels the engine did not send.
pub(crate) struct Cube<'a> {
    cells: HashMap<(usize, usize, String), CubeRow<'a>>,
    /// Row member paths of each row depth (levels sent by the engine: in its order).
    pub(crate) order: HashMap<usize, Vec<Vec<Value>>>,
}

impl<'a> Cube<'a> {
    pub(crate) fn new(
        ds: &'a Dataset,
        r_i: &[usize],
        c_i: &[usize],
        v_i: &[usize],
        need: (usize, usize),
    ) -> Cube<'a> {
        let (nr, nc) = (r_i.len(), c_i.len());
        let path = |row: &[Value], r: usize, c: usize| {
            path_key(
                r_i.iter()
                    .take(r)
                    .chain(c_i.iter().take(c))
                    .map(|i| row.get(*i).unwrap_or(&Value::Null)),
            )
        };
        let mut cells = HashMap::new();
        for (k, row) in ds.rows.iter().enumerate() {
            cells
                .entry((nr, nc, path(row, nr, nc)))
                .or_insert_with(|| CubeRow {
                    cells: Cow::Borrowed(row),
                    at: Some(Place::Leaf(k)),
                });
        }
        let mut order: HashMap<usize, Vec<Vec<Value>>> = HashMap::new();
        let mut sent = std::collections::HashSet::new();
        for (n, l) in ds.subtotals.iter().enumerate() {
            if l.rows > nr || l.cols > nc || (l.rows, l.cols) == (nr, nc) {
                continue;
            }
            sent.insert((l.rows, l.cols));
            for (k, row) in l.data.iter().enumerate() {
                cells
                    .entry((l.rows, l.cols, path(row, l.rows, l.cols)))
                    .or_insert_with(|| CubeRow {
                        cells: Cow::Borrowed(row),
                        at: Some(Place::Level(n, k)),
                    });
            }
            if l.cols == 0 && l.rows > 0 {
                order.insert(
                    l.rows,
                    l.data
                        .iter()
                        .take(MAX_MATRIX_ROWS)
                        .map(|row| prefix(row, r_i, l.rows))
                        .collect(),
                );
            }
        }
        // the levels the engine did not send: additive values added up
        for r in 0..=need.0.min(nr) {
            for c in 0..=need.1.min(nc) {
                if (r, c) == (nr, nc) || sent.contains(&(r, c)) {
                    continue;
                }
                let mut sums: HashMap<String, Vec<Value>> = HashMap::new();
                for row in &ds.rows {
                    let e = sums.entry(path(row, r, c)).or_insert_with(|| {
                        let mut s = vec![Value::Null; row.len()];
                        for i in r_i.iter().take(r).chain(c_i.iter().take(c)) {
                            if let (Some(slot), Some(x)) = (s.get_mut(*i), row.get(*i)) {
                                *slot = x.clone();
                            }
                        }
                        s
                    });
                    for vi in v_i {
                        let add = |col: &Col| additive(col, ds) && !col.untotalled_at(r, c);
                        let add = ds.cols.get(*vi).is_some_and(add);
                        if let (true, Some(x)) = (add, row.get(*vi).and_then(amount))
                            && let Some(slot) = e.get_mut(*vi)
                        {
                            *slot = json_num(amount(slot).unwrap_or(0.0) + x);
                        }
                    }
                }
                for (k, s) in sums {
                    let row = CubeRow {
                        cells: Cow::Owned(s),
                        at: None,
                    };
                    cells.insert((r, c, k), row);
                }
            }
        }
        Cube { cells, order }
    }

    /// Whether the value of column `col` was not computed at a level, `hit` its row there: a member without any
    /// row has none, where every row is there.
    pub(crate) fn untotalled(
        ds: &Dataset,
        col: Option<&Col>,
        (r, c): (usize, usize),
        hit: Option<&CubeRow<'_>>,
    ) -> bool {
        col.is_some_and(|x| x.untotalled_at(r, c)) && (hit.is_some() || ds.truncated || ds.body.is_some())
    }

    pub(crate) fn get(&self, r: usize, c: usize, key: String) -> Option<&CubeRow<'a>> {
        self.cells.get(&(r, c, key))
    }
}

fn json_num(x: f64) -> Value {
    if let Some(t) = crate::fmt::infinite_name(x) {
        return Value::String(t.into());
    }
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

pub(crate) fn prefix(row: &[Value], r_i: &[usize], d: usize) -> Vec<Value> {
    r_i.iter()
        .take(d)
        .map(|i| row.get(*i).cloned().unwrap_or(Value::Null))
        .collect()
}

/// Which totals of a matrix are drawn, and what they are called.
pub(crate) struct TotalsShown {
    rows: bool,
    cols: bool,
    row_label: Option<String>,
    col_label: Option<String>,
}

impl TotalsShown {
    /// The built-in matrix's, from its `format.table`.
    pub(crate) fn of_table(table: &Value) -> TotalsShown {
        let o = TotalsOpt::of_table(table);
        TotalsShown {
            rows: o.rows,
            cols: o.cols,
            row_label: o.row_label,
            col_label: o.col_label,
        }
    }

    /// Those of BIcraft Matrix, both called `label`.
    pub(crate) fn of_ours(rows: bool, cols: bool, label: String) -> TotalsShown {
        TotalsShown {
            rows,
            cols,
            row_label: Some(label.clone()),
            col_label: Some(label),
        }
    }
}

/// Of each row of matrix data `ds`, whether it stands under a member that is not expanded, on its rows or its
/// columns: the matrix draws the member's own values in its place.
pub(crate) fn folded_rows(ds: &Dataset) -> Vec<bool> {
    let of = |rc: Rc| -> Vec<usize> {
        let all = ds.cols.iter().enumerate();
        all.filter(|(_, c)| c.rc == rc)
            .map(|(i, _)| i)
            .take(MAX_MATRIX_LEVELS)
            .collect()
    };
    let (r_i, c_i) = (of(Rc::Cat), of(Rc::Col));
    let (nr, nc) = (r_i.len(), c_i.len());
    let row_shut =
        |row: &[Value], r: usize| !row_open(ds.row_exp.as_ref(), ds.row_levels, nr, &prefix(row, &r_i, r));
    let col_shut = |row: &[Value], c: usize| {
        let exp = ds.col_exp.as_ref();
        !exp.is_some_and(|e| e.expanded(&prefix(row, &c_i, c), nc))
    };
    ds.rows
        .iter()
        .map(|row| (1..nr).any(|r| row_shut(row, r)) || (1..nc).any(|c| col_shut(row, c)))
        .collect()
}

/// The subtotals and totals that a matrix draws for the members of rows `given` of its data, and its grand total
/// last, as rows of texts beside those of `ds`: the total's name stands in the first column it adds up.
pub(crate) fn matrix_totals(
    ds: &Dataset,
    shown: &TotalsShown,
    given: &[Vec<Value>],
    ctx: &Ctx<'_>,
) -> Vec<Vec<String>> {
    let of = |rc: &dyn Fn(Rc) -> bool| -> Vec<usize> {
        let all = ds.cols.iter().enumerate();
        all.filter(|(_, c)| rc(c.rc)).map(|(i, _)| i).collect()
    };
    let mut r_i = of(&|c| c == Rc::Cat);
    let mut c_i = of(&|c| c == Rc::Col);
    r_i.truncate(MAX_MATRIX_LEVELS);
    c_i.truncate(MAX_MATRIX_LEVELS);
    let v_i = of(&|c| !matches!(c, Rc::Cat | Rc::Col | Rc::Tip));
    let (nr, nc) = (r_i.len(), c_i.len());
    if v_i.is_empty() || ds.rows.is_empty() {
        return Vec::new();
    }
    let cube = Cube::new(ds, &r_i, &c_i, &v_i, (nr, nc));
    let word = |own: &Option<String>, per: &[LevelTotal], d: usize| {
        let level = per.get(d).and_then(|l| l.label.clone());
        level
            .or_else(|| own.clone())
            .unwrap_or_else(|| ctx.t("total", "Total"))
    };
    let on = |per: &[LevelTotal], d: usize| per.get(d).is_none_or(|l| l.show);
    let mut out = Vec::new();
    // a member whose own members are not shown has its values in their place, whatever the switches say
    let row_shut = |row: &[Value], r: usize| {
        r > 0 && !row_open(ds.row_exp.as_ref(), ds.row_levels, nr, &prefix(row, &r_i, r))
    };
    let col_shut = |row: &[Value], c: usize| {
        c > 0
            && !ds
                .col_exp
                .as_ref()
                .is_some_and(|e| e.expanded(&prefix(row, &c_i, c), nc))
    };
    for r in (0..=nr).rev() {
        let rows_on = r == nr || (shown.rows && on(&ds.row_level_totals, r));
        for c in (0..=nc).rev() {
            let cols_on = c == nc || (shown.cols && on(&ds.col_level_totals, c));
            if (r, c) == (nr, nc) {
                continue;
            }
            let mut seen = std::collections::HashSet::new();
            for row in given {
                if !(rows_on || row_shut(row, r)) || !(cols_on || col_shut(row, c)) {
                    continue;
                }
                // (nothing under a member that is not expanded)
                if (1..r).any(|up| row_shut(row, up)) || (1..c).any(|up| col_shut(row, up)) {
                    continue;
                }
                let at: Vec<usize> = r_i.iter().take(r).chain(c_i.iter().take(c)).copied().collect();
                let key = path_key(at.iter().map(|i| row.get(*i).unwrap_or(&Value::Null)));
                if !seen.insert(key.clone()) {
                    continue;
                }
                let hit = cube.get(r, c, key);
                let mut texts = vec![String::new(); ds.cols.len()];
                let mut told = false;
                for i in &v_i {
                    let Some(col) = ds.cols.get(*i) else { continue };
                    let text = if Cube::untotalled(ds, Some(col), (r, c), hit) {
                        not_computed(ctx)
                    } else if col.image || col.spark.is_some() {
                        String::new()
                    } else {
                        hit.and_then(|h| Some((h.cells.get(*i).filter(|x| !x.is_null())?, h.cf(ds, *i))))
                            .map(|(x, cf)| fmt_cell(x, cf.as_ref(), &ctx.loc, false))
                            .unwrap_or_default()
                    };
                    told |= !text.is_empty();
                    if let Some(t) = texts.get_mut(*i) {
                        *t = text;
                    }
                }
                if !told {
                    continue;
                }
                for i in at {
                    let x = row.get(i).unwrap_or(&Value::Null);
                    let cf = ds.cols.get(i).map(Col::cf);
                    if let Some(t) = texts.get_mut(i) {
                        *t = fmt_cell(x, cf.as_ref(), &ctx.loc, false);
                    }
                }
                let names = [
                    (r_i.get(r), word(&shown.row_label, &ds.row_level_totals, r)),
                    (c_i.get(c), word(&shown.col_label, &ds.col_level_totals, c)),
                ];
                for (i, name) in names {
                    if let Some(t) = i.and_then(|i| texts.get_mut(*i)) {
                        *t = name;
                    }
                }
                out.push(texts);
            }
        }
    }
    out
}

pub fn matrix_body(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    if !ds.cols.iter().any(|c| matches!(c.rc, Rc::Cat | Rc::Col)) {
        return table_body(cv, ds, b, f, ctx);
    }
    let make = || matrix_grid(ds, b, f, ctx);
    let grid = match ds.mark {
        Some(mark) => {
            // (a wide matrix has the cells of the columns in view only)
            let own = (&ds.cols, b.w, ctx.scrolled_across());
            ctx.fonts
                .grid(kept_key(mark, own, &Layout::default(), f, ctx), make)
        }
        None => Arc::new(make()),
    };
    let mut lay = grid.lay.clone();
    lay.kept = Some(Arc::clone(&grid));
    lay.first = ctx.scrolled_to();
    lay.first_col = ctx.scrolled_across();
    lay.further = lay.rows.is_some() && ctx.reads_further();
    // Fluent 2: the grid under the visual's Filter button (Desktop 2.161.732.0)
    if ctx.fluent2 && !ctx.classic {
        let top = action_band(cv, ctx, b, f, false);
        let rest = Bx {
            w: b.w,
            h: (b.h - top).max(0.0),
        };
        if let Some(mut g) = cv.layer(0.0, top, rest.w.max(1.0), rest.h.max(1.0)) {
            draw_matrix(&mut g, rest, &grid, &lay, ctx);
            cv.draw(&g, 0.0, top, 1.0);
        }
        return;
    }
    draw_matrix(cv, b, &grid, &lay, ctx);
}

fn draw_matrix(cv: &mut Canvas, b: Bx, grid: &Kept, lay: &Layout, ctx: &Ctx<'_>) {
    grid_table(
        cv,
        ctx,
        b,
        &grid.heads,
        &grid.body,
        grid.total.as_deref(),
        &grid.tops,
        true,
        lay,
        &|_| None,
    );
}

/// The rows of a matrix, its headers and its points, `b` wide.
fn matrix_grid(ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) -> Kept {
    let (cols, rows) = (&ds.cols, &ds.rows);
    let is_n: Vec<bool> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| is_num_col(c, rows, i))
        .collect();
    let r_i: Vec<usize> = (0..cols.len())
        .filter(|i| cols.get(*i).is_some_and(|c| c.rc == Rc::Cat))
        .take(MAX_MATRIX_LEVELS)
        .collect();
    let c_i: Vec<usize> = (0..cols.len())
        .filter(|i| cols.get(*i).is_some_and(|c| c.rc == Rc::Col))
        .take(MAX_MATRIX_LEVELS)
        .collect();
    // the value columns, whatever their values are: numbers, dates, texts, sparklines (drawn in
    // every cell, the totals' too) and images
    let v_i: Vec<usize> = (0..cols.len())
        .filter(|i| {
            cols.get(*i)
                .is_some_and(|c| !matches!(c.rc, Rc::Cat | Rc::Col | Rc::Tip))
        })
        .collect();
    let opt = TotalsOpt::of(f);
    let (nr, nc) = (r_i.len(), c_i.len());
    // which members show their children: the engine's expansion (Desktop's `expansionStates`),
    // else a uniform depth (`row_levels`; one level of column groups)
    let row_open = |p: &[Value]| row_open(ds.row_exp.as_ref(), ds.row_levels, nr, p);
    let col_open = |p: &[Value]| ds.col_exp.as_ref().is_some_and(|e| e.expanded(p, nc));
    // per-level subtotal switches and labels: the entry of the field a subtotal totals over
    // (level 0: the grand total), else the visual's label, else "Total"
    let total_word = ctx.t("total", "Total");
    let lvl_show = |l: &[LevelTotal], d: usize| l.get(d).is_none_or(|x| x.show);
    let lvl_label = |l: &[LevelTotal], d: usize, all: &Option<String>| {
        l.get(d)
            .and_then(|x| x.label.clone())
            .or_else(|| all.clone())
            .unwrap_or_else(|| total_word.clone())
    };
    let row_sub = |d: usize| opt.rows && lvl_show(&ds.row_level_totals, d);
    let col_sub = |d: usize| opt.cols && lvl_show(&ds.col_level_totals, d);
    let row_label = |d: usize| lvl_label(&ds.row_level_totals, d, &opt.row_label);
    let col_label = |d: usize| lvl_label(&ds.col_level_totals, d, &opt.col_label);
    let cube = Cube::new(ds, &r_i, &c_i, &v_i, (nr, nc));
    let engine = !ds.subtotals.is_empty();
    let n_v = v_i.len().max(1);
    let col_cf = |vi: Option<&usize>| vi.and_then(|i| cols.get(*i)).map(|c| c.cf());
    // column member paths per depth, ascending; a window of the body rows (#35) holds the leaves
    // of its rows only: the column members come from the grand total's levels too, so every
    // window has the same columns
    let col_paths = |d: usize| -> Vec<Vec<Value>> {
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<Vec<Value>> = Vec::new();
        let totals = ds
            .subtotals
            .iter()
            .filter(|l| ds.body.is_some() && l.rows == 0 && l.cols >= d)
            .flat_map(|l| l.data.iter());
        for r in rows.iter().chain(totals) {
            let p = prefix(r, &c_i, d);
            if seen.insert(path_key(p.iter())) {
                out.push(p);
                if out.len() >= MAX_MATRIX_COLUMNS * 4 {
                    break;
                }
            }
        }
        out.sort_by(|a, b| {
            a.iter()
                .zip(b.iter())
                .enumerate()
                .map(|(l, (x, y))| cmp_col(ctx.order, c_i.get(l).and_then(|i| cols.get(*i)), x, y))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out
    };
    let col_levels: Vec<Vec<Vec<Value>>> = (1..=nc).map(col_paths).collect();
    let ck_n = col_levels.first().map_or(0, Vec::len);
    let any_add = v_i
        .iter()
        .filter_map(|i| cols.get(*i))
        .any(|c| additive(c, ds) || !c.untotalled.is_empty());
    // the column slots: members (collapsed or leaves), then an expanded member's children and
    // its subtotal, then the grand total (Desktop 2.158)
    let mut slots_c: Vec<ColSlot> = Vec::new();
    if nc == 0 {
        slots_c.push(ColSlot::Leaf(Vec::new()));
    } else {
        let mut stack: Vec<(Vec<Value>, bool)> = col_levels
            .first()
            .into_iter()
            .flatten()
            .rev()
            .map(|p| (p.clone(), false))
            .collect();
        while let Some((p, closing)) = stack.pop() {
            if slots_c.len() >= MAX_MATRIX_COLUMNS {
                break;
            }
            if closing {
                slots_c.push(ColSlot::Sub(p));
                continue;
            }
            if !col_open(&p) {
                slots_c.push(ColSlot::Leaf(p));
                continue;
            }
            if col_sub(p.len()) && !v_i.is_empty() {
                stack.push((p.clone(), true));
            }
            let kids: Vec<&Vec<Value>> = col_levels
                .get(p.len())
                .into_iter()
                .flatten()
                .filter(|c| c.starts_with(&p))
                .collect();
            for k in kids.into_iter().rev() {
                stack.push((k.clone(), false));
            }
        }
    }
    // the matrices the renderer drew whole before the column window keep their every cell
    let windowed = slots_c.len() > WINDOW_FROM;
    if nc > 0 && col_sub(0) && !v_i.is_empty() && (engine || (ck_n > 1 && any_add)) {
        slots_c.push(ColSlot::Sub(Vec::new()));
    }
    // the value columns: (column slot, value field)
    let slots: Vec<(usize, usize)> = (0..slots_c.len())
        .flat_map(|s| (0..n_v).map(move |j| (s, j)))
        .collect();
    let col_text = |d: usize, x: &Value| fmt_cell(x, col_cf(c_i.get(d)).as_ref(), &ctx.loc, false);
    let value_name = |j: usize| {
        v_i.get(j)
            .and_then(|i| cols.get(*i))
            .map(|c| c.name.clone())
            .unwrap_or_default()
    };
    // header rows: one per displayed column level (the last one merged with the value names
    // when there is one value), a member's label over its columns, "Total" over a subtotal
    let depth_l = slots_c
        .iter()
        .map(|s| match s {
            ColSlot::Leaf(p) => p.len(),
            ColSlot::Sub(p) => p.len() + 1,
        })
        .max()
        .unwrap_or(0)
        .max(usize::from(nc > 0));
    // (group key, text, bold) of slot `s` at header row `k`
    let head_at = |s: usize, k: usize| -> (String, String, bool) {
        match slots_c.get(s) {
            Some(ColSlot::Leaf(p) | ColSlot::Sub(p)) if k < p.len() => (
                format!("m{}", path_key(p.iter().take(k + 1))),
                p.get(k).map(|x| col_text(k, x)).unwrap_or_default(),
                false,
            ),
            Some(ColSlot::Sub(p)) if k == p.len() => (format!("t{s}"), col_label(p.len()), true),
            _ => (format!("b{s}"), String::new(), false),
        }
    };
    let row_head = r_i
        .first()
        .and_then(|i| cols.get(*i))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    let col_name = |k: usize| {
        c_i.get(k)
            .and_then(|i| cols.get(*i))
            .map(|c| c.name.clone())
            .unwrap_or_default()
    };
    let top_n = if nc == 0 {
        0
    } else if n_v > 1 {
        depth_l
    } else {
        depth_l.saturating_sub(1)
    };
    let mut tops: Vec<Vec<(String, usize, bool)>> = Vec::new();
    for k in 0..top_n {
        let mut row = vec![(col_name(k), 1usize, false)];
        let mut last: Option<String> = None;
        for s in 0..slots_c.len() {
            let (key, t, bold) = head_at(s, k);
            match row.last_mut() {
                Some(cell) if last.as_ref() == Some(&key) => cell.1 += n_v,
                _ => row.push((t, n_v, bold)),
            }
            last = Some(key);
        }
        tops.push(row);
    }
    let mut heads = vec![Head {
        t: row_head,
        num: false,
        bold: false,
    }];
    for (s, j) in &slots {
        let total = matches!(slots_c.get(*s), Some(ColSlot::Sub(_)));
        let (t, bold) = if nc == 0 || n_v > 1 {
            (value_name(*j), total)
        } else {
            let (_, t, bold) = head_at(*s, depth_l.saturating_sub(1));
            (t, bold)
        };
        // a text reads from its start, as in a table
        let num = v_i.get(*j).is_none_or(|i| is_n.get(*i) != Some(&false));
        heads.push(Head { t, num, bold });
    }
    // each column slot's member path key, once (a cell's key joins its row's and its column's)
    let slot_keys: Vec<String> = slots_c
        .iter()
        .map(|s| match s {
            ColSlot::Leaf(c) | ColSlot::Sub(c) => path_key(c.iter()),
        })
        .collect();
    // the cells of a row member path in the value columns `vc` (indices into `slots`)
    let cells_of = |p: &[Value], bold: bool, vc: &[usize]| -> Vec<Cell> {
        let r = p.len();
        let row_key = path_key(p.iter());
        // the level read for the last column slot: its value fields' columns follow each other
        let mut last: Option<(usize, Option<&CubeRow<'_>>)> = None;
        vc.iter()
            .filter_map(|g| slots.get(*g))
            .map(|(s, j)| {
                let vi = v_i.get(*j);
                let (cp, leaf) = match slots_c.get(*s) {
                    Some(ColSlot::Leaf(c)) => (c.as_slice(), true),
                    Some(ColSlot::Sub(c)) => (c.as_slice(), false),
                    None => (&[][..], false),
                };
                let hit = match last {
                    Some((ls, hit)) if ls == *s => hit,
                    _ => {
                        // a path's key is empty only when the path is
                        let col_key = slot_keys.get(*s).map_or("", String::as_str);
                        let key = match (row_key.is_empty(), col_key.is_empty()) {
                            (true, _) => col_key.to_string(),
                            (_, true) => row_key.clone(),
                            _ => format!("{row_key}\u{1}{col_key}"),
                        };
                        let hit = cube.get(r, cp.len(), key);
                        last = Some((*s, hit));
                        hit
                    }
                };
                if Cube::untotalled(ds, vi.and_then(|i| cols.get(*i)), (r, cp.len()), hit) {
                    let mut cell = Cell::text(not_computed(ctx));
                    cell.bold = bold || !leaf;
                    return cell;
                }
                let x = hit.and_then(|h| vi.and_then(|i| h.cells.get(*i)));
                if let Some(st) = vi.and_then(|i| ds.cols.get(*i)).and_then(|c| c.spark.as_ref()) {
                    return spark_cell(x.unwrap_or(&Value::Null), st, ctx);
                }
                if vi.and_then(|i| ds.cols.get(*i)).is_some_and(|c| c.image) {
                    let mut cell = image_cell(x.unwrap_or(&Value::Null));
                    cell.bold = bold || !leaf;
                    return cell;
                }
                let t = x
                    .filter(|x| !x.is_null())
                    .map(|x| fmt_cell(x, vi.and_then(|i| hit?.cf(ds, *i)).as_ref(), &ctx.loc, false))
                    .unwrap_or_default();
                let st = hit.and_then(|h| match &h.at {
                    Some(Place::Leaf(k)) => vi.and_then(|i| ds.styles.get(&(*k, *i))),
                    _ => None,
                });
                let cs = vi.and_then(|i| f.col_styles.get(i));
                let mut cell = Cell::styled(t, if leaf { st } else { None }, cs);
                cell.bold = bold || !leaf;
                cell.value = Some(x.map(|x| plain_cell(x, &ctx.loc)).unwrap_or_default());
                // a matrix value takes no image URL icon (Desktop 2.160)
                if url_icon(&cell.icon) {
                    cell.icon = None;
                }
                cell
            })
            .collect()
    };
    let blank_cells = |vc: &[usize]| -> Vec<Cell> { vc.iter().map(|_| Cell::default()).collect() };
    let label = |d: usize, x: &Value| -> String {
        let t = fmt_cell(x, col_cf(r_i.get(d)).as_ref(), &ctx.loc, false);
        if t.is_empty() { ctx.blank() } else { t }
    };
    // row member paths per depth: the engine's order for subtotal levels, else the data's
    let leaves: Vec<&[Value]> = rows.iter().map(Vec::as_slice).collect();
    let levels = member_levels(&leaves, &cube.order, &r_i, MAX_MATRIX_ROWS);
    let mut items = outline(&levels, &row_open, &|d| opt.bottom && row_sub(d), MAX_BODY_ROWS);
    // a window of the body rows read past the snapshot's (`visual.rows`, #35): its data holds
    // the members above its first row too, which are not its rows
    if let Some(w) = ds.body {
        items.drain(..w.lead.min(items.len()));
        items.truncate(w.count);
    }
    // a level above the deepest one shown is bold, expanded or not (Desktop 2.158); a window's
    // deepest level is the whole matrix's
    let deepest = ds
        .body
        .map(|w| w.depth)
        .unwrap_or_else(|| items.iter().map(|(p, _)| p.len()).max().unwrap_or(0));
    // the row headers' +/- buttons ("+/- icons") and menus: a member with children, or one of
    // the deepest level shown when the hierarchy has more levels (the drill state says so)
    let buttons = f
        .raw
        .get("table")
        .and_then(|t| t.get("expand_buttons"))
        .and_then(Value::as_bool)
        == Some(true);
    let more_levels = f.drill.get("matrix").and_then(Value::as_bool) == Some(true)
        && f.drill
            .get("role")
            .and_then(Value::as_str)
            .is_some_and(|r| r.eq_ignore_ascii_case("Rows"))
        && f.drill.get("can_down").and_then(Value::as_bool) == Some(true);
    // each value cell is a data point: its row members' and column members' values (a subtotal
    // cell holds fewer of them, the grand total's none of the rows')
    let ix_on = ctx.ix.on();
    let field_name = |i: &usize| cols.get(*i).map(|c| c.name.clone()).unwrap_or_default();
    let hits_of = |p: &[Value], cells: &[Cell], vc: &[usize]| -> Vec<CellHit> {
        if !ix_on {
            return Vec::new();
        }
        vc.iter()
            .enumerate()
            .filter_map(|(n, g)| {
                let (s, j) = slots.get(*g)?;
                let cp = match slots_c.get(*s) {
                    Some(ColSlot::Leaf(c) | ColSlot::Sub(c)) => c.as_slice(),
                    None => &[][..],
                };
                let pt: crate::hits::Point = r_i
                    .iter()
                    .zip(p)
                    .chain(c_i.iter().zip(cp))
                    .map(|(c, v)| (*c, v.clone()))
                    .collect();
                if pt.is_empty() {
                    return None;
                }
                let mut tip: Vec<(String, String)> = r_i
                    .iter()
                    .zip(p)
                    .enumerate()
                    .map(|(d, (c, v))| (field_name(c), label(d, v)))
                    .collect();
                tip.extend(
                    c_i.iter()
                        .zip(cp)
                        .enumerate()
                        .map(|(d, (c, v))| (field_name(c), col_text(d, v))),
                );
                tip.push((
                    value_name(*j),
                    cells.get(n).map(|c| c.t.clone()).unwrap_or_default(),
                ));
                Some((g + 1, pt, tip, v_i.get(*j).copied()))
            })
            .collect()
    };
    // a row header is a data point too: its row members' values
    let head_of = |p: &[Value]| -> Option<(crate::hits::Point, Vec<(String, String)>)> {
        if !ix_on || p.is_empty() {
            return None;
        }
        let pt: crate::hits::Point = r_i.iter().zip(p).map(|(c, v)| (*c, v.clone())).collect();
        let tip = r_i
            .iter()
            .zip(p)
            .enumerate()
            .map(|(d, (c, v))| (field_name(c), label(d, v)))
            .collect();
        Some((pt, tip))
    };
    // a member's +/- button: one with children, or of the deepest level when there are more
    let btn_of = |d: usize, kind: &RowKind| {
        let expandable = d < nr || (d == nr && more_levels);
        (buttons && expandable).then_some(matches!(kind, RowKind::Open))
    };
    // a body row over the value columns `vc`: its row header, its cells and their points
    // (`None`: the one row of a matrix without row fields)
    let row_of = |item: Option<&(Vec<Value>, RowKind)>, vc: &[usize]| -> (Vec<Cell>, Vec<CellHit>) {
        let Some((p, kind)) = item else {
            let cells = cells_of(&[], false, vc);
            let hits = hits_of(&[], &cells, vc);
            let mut row = vec![Cell::text(String::new())];
            row.extend(cells);
            return (row, hits);
        };
        let d = p.len();
        match kind {
            RowKind::Closing => {
                // "Total" at the children's indent (Desktop 2.158)
                let mut row = vec![Cell {
                    t: row_label(d),
                    bold: true,
                    ind: d,
                    ..Cell::default()
                }];
                let cells = cells_of(p, true, vc);
                let hits = hits_of(p, &cells, vc);
                row.extend(cells);
                (row, hits)
            }
            RowKind::Open | RowKind::Shut => {
                let bold = d < deepest;
                let mut row = vec![Cell {
                    t: label(d.saturating_sub(1), p.last().unwrap_or(&Value::Null)),
                    value: Some(plain_cell(p.last().unwrap_or(&Value::Null), &ctx.loc)),
                    bold,
                    ind: d.saturating_sub(1),
                    btn: btn_of(d, kind),
                    ..Cell::default()
                }];
                if matches!(kind, RowKind::Shut) || (!opt.bottom && row_sub(d)) {
                    let cells = cells_of(p, bold, vc);
                    let hits = hits_of(p, &cells, vc);
                    row.extend(cells);
                    (row, hits)
                } else {
                    row.extend(blank_cells(vc));
                    (row, Vec::new())
                }
            }
        }
    };
    let row_items: Vec<Option<&(Vec<Value>, RowKind)>> = r_i
        .is_empty()
        .then_some(None)
        .into_iter()
        .chain(items.iter().map(Some))
        .collect();
    let n_top = levels.first().map_or(0, Vec::len);
    let has_total = !r_i.is_empty() && row_sub(0) && (engine || (n_top > 1 && any_add));
    let total_of = |vc: &[usize]| -> Option<Vec<Cell>> {
        has_total.then(|| {
            let mut t = vec![Cell::text(row_label(0))];
            t.extend(cells_of(&[], true, vc));
            t
        })
    };
    // the row headers are grid column 0; a value field's width goes to each of its columns
    let first_row = r_i.first().copied();
    let mut lay = Layout::of(f, &|c| (Some(c) == first_row).then_some(0));
    let by_data = Layout::of(f, &|c| (c < cols.len()).then_some(c));
    // (its alignment too)
    for (dc, al) in by_data.align {
        let columns = slots
            .iter()
            .enumerate()
            .filter(|(_, (_, sj))| v_i.get(*sj) == Some(&dc));
        for (g, _) in columns {
            lay.align.insert(g.saturating_add(1), al);
        }
    }
    lay.widths.clear();
    for (dc, w) in by_data.widths {
        if Some(dc) == first_row {
            lay.widths.insert(0, w);
        } else if let Some(j) = v_i.iter().position(|x| *x == dc) {
            for (g, (_, sj)) in slots.iter().enumerate() {
                if *sj == j {
                    lay.widths.insert(g.saturating_add(1), w);
                }
            }
        }
    }
    // past `WINDOW_FROM` column groups, the cells of a window of columns (#35): every column's
    // width from its header, the first rows and the total row; the cells of the columns in view
    // and of the last ones
    let all: Vec<usize> = (0..slots.len()).collect();
    let window = windowed.then(|| {
        let sample_n = (WIDTH_SAMPLE_CELLS / slots.len().max(1)).clamp(1, WIDTH_SAMPLE_ROWS);
        let sample: Vec<Vec<Cell>> = row_items
            .iter()
            .take(sample_n)
            .map(|item| row_of(*item, &all).0)
            .collect();
        let sample: Vec<&Vec<Cell>> = sample.iter().collect();
        let natural = natural_widths(ctx, &lay, &heads, &sample, &[], total_of(&all).as_deref(), &tops);
        let w: Vec<f32> = natural
            .iter()
            .enumerate()
            .map(|(i, n)| lay.widths.get(&i).copied().or(lay.default_width).unwrap_or(*n))
            .collect();
        ColWindow {
            cols: window_cols(&w, b.w, ctx.scrolled_across()),
            widths: natural,
        }
    });
    let vc: Vec<usize> = match &window {
        Some(win) => win.cols.iter().filter_map(|c| c.checked_sub(1)).collect(),
        None => all,
    };
    let mut heads_pt: Vec<Option<(crate::hits::Point, Vec<(String, String)>)>> = Vec::new();
    let mut menu: Vec<Option<(Vec<Value>, Option<bool>)>> = Vec::new();
    let mut cell_hits: Vec<Vec<CellHit>> = Vec::new();
    let mut body: Vec<Vec<Cell>> = Vec::new();
    for item in &row_items {
        let (row, hits) = row_of(*item, &vc);
        body.push(row);
        cell_hits.push(hits);
        match item {
            Some((p, kind @ (RowKind::Open | RowKind::Shut))) => {
                menu.push(Some((p.clone(), btn_of(p.len(), kind))));
                heads_pt.push(head_of(p));
            }
            _ => {
                menu.push(None);
                heads_pt.push(None);
            }
        }
    }
    let total = total_of(&vc);
    lay.window = window;
    lay.row_menu = Arc::new(menu);
    lay.row_heads = Arc::new(heads_pt);
    lay.cell_hits = Arc::new(cell_hits);
    // a window of the body rows: drawn at its place among every body row of the matrix, whose
    // scroll range they make when the app reads them as the reader scrolls (#35)
    if let Some(w) = ds.body
        && !r_i.is_empty()
    {
        lay.rows = Some(w.all);
        lay.offset = ds.offset;
    }
    Kept {
        body,
        heads,
        total,
        tops,
        lay,
        ..Kept::default()
    }
}

/// A matrix column: a column member shown with its values (a leaf, or collapsed), or the
/// subtotal of an expanded member (empty path: the grand total).
enum ColSlot {
    Leaf(Vec<Value>),
    Sub(Vec<Value>),
}

/// A matrix row: an expanded member, a collapsed one (or a leaf), or the subtotal row of an
/// expanded member at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Open,
    Shut,
    Closing,
}

#[cfg(test)]
#[path = "tables_tests.rs"]
mod tests;
