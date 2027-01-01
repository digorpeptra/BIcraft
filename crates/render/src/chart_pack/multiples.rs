//! The small multiples of BIcraft Gauge / KPI+ and BIcraft Ring (docs/formats/waterfall-gauge.md "Small
//! multiples"): the rows of each value of the field, the grid of their cells, and a drawing put in its cell. The
//! Rust twin of `crates/engine/src/chart_pack/multiples.ts`.
//!
//! Role: render visual

use serde_json::{Value, json};

use super::table::BAR;
use super::{Out, cell_label, lang_of};
use crate::direction::Kept;
use crate::item_scroll::{Reader, View};
use crate::spec::{Prim, r2};
use crate::visual_words;

/// Most small multiples in view at once; the others scroll.
pub const MAX_CELLS: usize = 36;
/// The space between two small multiples.
pub(crate) const GAP: f64 = 8.0;
/// The least width of a small multiple.
const LEAST_W: f64 = 64.0;

/// The rows of each small multiple, by the text of cell `cell` in the order first seen, a blank
/// one named `(Blank)`; `None` when no row has a value there.
pub(crate) fn groups(input: &Value, rows: &[&[Value]], cell: usize) -> Option<Vec<(String, Vec<usize>)>> {
    if !rows.iter().any(|r| r.get(cell).is_some_and(|v| !v.is_null())) {
        return None;
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut places: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        let mut name = cell_label(input, cell, r.get(cell));
        if name.is_empty() {
            name = visual_words::word(lang_of(input), "(Blank)").to_string();
        }
        match places.get(&name).and_then(|g| groups.get_mut(*g)) {
            Some(g) => g.1.push(i),
            None => {
                places.insert(name.clone(), groups.len());
                groups.push((name, vec![i]));
            }
        }
    }
    Some(groups)
}

/// The cells of a grid: those in view, its columns, and each cell's width and height.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cells {
    pub view: View,
    pub shown: usize,
    pub cols: usize,
    pub wide: f64,
    pub high: f64,
}

impl Cells {
    /// The grid of `all` small multiples in `w`×`h` pixels, each at least `least` high; what has no room scrolls.
    pub fn of(input: &Value, all: usize, (w, h): (f64, f64), least: f64) -> Cells {
        // the largest grid of at most `n` cells that have that room in `w` pixels
        let fitting = |n: usize, w: f64| {
            let fits = |n: &usize| {
                let (_, cw, ch) = grid(*n, w, h);
                cw >= LEAST_W && ch >= least
            };
            let n = (2..=n).rev().find(fits).unwrap_or(1);
            (n, grid(n, w, h))
        };
        let reader = Reader::of(input);
        let (mut shown, (mut cols, mut wide, mut high)) = fitting(all.min(MAX_CELLS), w);
        // with a scroll bar at its right, whole rows of cells
        let mut view = View::new(reader, all, shown, 1);
        if view.bar {
            (shown, (cols, wide, high)) = fitting(all.min(MAX_CELLS), w - BAR);
            shown = shown.div_ceil(cols) * cols;
            view = View::new(reader, all, shown, cols);
        }
        Cells {
            view,
            shown,
            cols,
            wide,
            high,
        }
    }

    /// Where cell `j` of those in view stands.
    pub fn at(&self, j: usize) -> (f64, f64) {
        (
            (j % self.cols) as f64 * (self.wide + GAP),
            (j / self.cols) as f64 * (self.high + GAP),
        )
    }
}

/// The grid of `n` cells in a `w`×`h` visual: its columns, and each cell's width and height.
/// The columns give the largest of a cell's width and 1.5 times its height, whichever is the
/// smaller (the fewest columns on a tie).
fn grid(n: usize, w: f64, h: f64) -> (usize, f64, f64) {
    let size = |c: usize| {
        let r = n.div_ceil(c.max(1));
        (
            (w - GAP * (c as f64 - 1.0)) / c as f64,
            (h - GAP * (r as f64 - 1.0)) / r as f64,
        )
    };
    let mut best = (1, f64::NEG_INFINITY);
    for c in 1..=n.max(1) {
        let (cw, ch) = size(c);
        let s = cw.min(ch * 1.5);
        if s > best.1 {
            best = (c, s);
        }
    }
    let (cw, ch) = size(best.0);
    (best.0, cw, ch)
}

/// Adds the drawing `one` to `out` at (`dx`, `dy`), with its hits and what it keeps as it is.
pub(crate) fn put(out: &mut Out, one: Out, dx: f64, dy: f64) {
    let base = out.prims.len();
    out.kept.extend(one.kept.iter().map(|x| Kept {
        from: x.from + base,
        to: x.to + base,
        cx: x.cx + dx,
    }));
    out.prims
        .extend(one.prims.into_iter().map(|p| shifted(p, dx, dy)));
    for mut hit in one.hits {
        if let Some(p) = hit.get("prim").and_then(Value::as_u64) {
            hit["prim"] = json!(p + base as u64);
        }
        out.hits.push(hit);
    }
}

/// Primitive `p` moved by (`dx`, `dy`).
fn shifted(mut p: Prim, dx: f64, dy: f64) -> Prim {
    let mv = |x: &mut f64, d: f64| *x = r2(*x + d);
    match &mut p {
        // (none of them draws any)
        Prim::Bands { .. } | Prim::Icon { .. } => {}
        Prim::Rect { x, y, .. } | Prim::Text { x, y, .. } => {
            mv(x, dx);
            mv(y, dy);
        }
        Prim::Line { x1, y1, x2, y2, .. } => {
            mv(x1, dx);
            mv(y1, dy);
            mv(x2, dx);
            mv(y2, dy);
        }
        Prim::Path { points, .. } | Prim::Poly { points, .. } => {
            for (x, y) in points.iter_mut() {
                mv(x, dx);
                mv(y, dy);
            }
        }
        Prim::Circle { cx, cy, .. } => {
            mv(cx, dx);
            mv(cy, dy);
        }
    }
    p
}
