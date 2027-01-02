//! The names of a category axis of several levels, a row for each level: the innermost level's names under
//! the categories, then each outer level's, once under the categories it holds, parted from its neighbour. Beside
//! bars, a column for each level, the innermost the nearest to them.
//! Role: render text layout

use crate::axes::line_h;
use crate::canvas::{Anchor, Canvas, Rgb};
use crate::charts::{fit, tx};
use crate::data::{Axis, ChartData, Ctx};

/// The levels shown at once from which an axis that does not say how to write its names takes a row for each:
/// Power BI Desktop 2.161.851.0 wrote five levels in five rows, and two on one line (G1180).
const DEEP: usize = 5;
/// The height of an outer level's row, in lines of text.
const ROW: f32 = 1.35;

/// The names of an axis of several levels.
pub(crate) struct Rows {
    /// The innermost level's name of each category.
    pub names: Vec<String>,
    /// The outer levels, the nearest first: each category's name there, and those above it.
    outer: Vec<Vec<Vec<String>>>,
}

impl Rows {
    /// The rows of the axis of `cd`; `None` when its names are on one line: one level, the report's
    /// "Concatenate labels" on, or few levels and nothing said.
    pub fn of(cd: &ChartData, x: &Axis) -> Option<Rows> {
        let levels = cd.more.len().saturating_add(1);
        if levels < 2 || x.concatenate.unwrap_or(levels < DEEP) {
            return None;
        }
        let name = |c: usize, l: usize| {
            cd.parts
                .get(c)
                .and_then(|p| p.get(l))
                .cloned()
                .unwrap_or_default()
        };
        let all = 0..cd.cats.len();
        let outer = (0..levels - 1).rev().map(|l| {
            let path = |c: usize| (0..=l).rev().map(|k| name(c, k)).collect();
            all.clone().map(path).collect()
        });
        Some(Rows {
            names: all.clone().map(|c| name(c, levels - 1)).collect(),
            outer: outer.collect(),
        })
    }

    /// The room of the outer rows, under the innermost names.
    pub fn room(&self, px: f32) -> f32 {
        self.outer.len() as f32 * line_h(px) * ROW
    }

    /// How wide the columns of the outer levels are beside bars, the nearest first: as their names are, `most` at
    /// most together.
    pub fn columns(&self, ctx: &Ctx<'_>, px: f32, most: f32) -> Vec<f32> {
        let widest = |paths: &Vec<Vec<String>>| {
            let mut names: Vec<&str> = paths
                .iter()
                .filter_map(|p| p.first())
                .map(String::as_str)
                .collect();
            names.dedup();
            let wide = names.iter().take(400).map(|n| crate::charts::tw(ctx, n, px));
            wide.fold(0.0f32, f32::max) + px
        };
        let all: Vec<f32> = self.outer.iter().map(widest).collect();
        let sum: f32 = all.iter().sum();
        let k = if sum > most { most / sum } else { 1.0 };
        all.into_iter().map(|w| w * k).collect()
    }

    /// Draws the outer columns leftwards from `right`, as wide as `columns` says, for the categories `shown`, each
    /// `step` high and centred at `y_of`; the lines that part two members go to `plot`, the foot of the bars.
    pub fn draw_beside(
        &self,
        cv: &mut Canvas,
        ctx: &Ctx<'_>,
        shown: &std::ops::Range<usize>,
        (step, px, ink): (f32, f32, Rgb),
        y_of: &dyn Fn(usize) -> f32,
        (right, plot, columns): (f32, f32, &[f32]),
    ) {
        let mut x1 = right;
        for (paths, wide) in self.outer.iter().zip(columns) {
            let x0 = x1 - wide;
            // the last name written, for those too close to be read
            let mut free = f32::NEG_INFINITY;
            for (from, last) in runs(paths, shown) {
                let (y0, y1) = (y_of(from) - step / 2.0, y_of(last) + step / 2.0);
                let y = (y0 + y1) / 2.0;
                if y - line_h(px) * 0.4 >= free {
                    let name = paths.get(from).and_then(|p| p.first()).map_or("", String::as_str);
                    let t = fit(ctx, name, wide - px * 0.6, px);
                    tx(cv, ctx, x1 - px * 0.6, y, &t, px, ink, Anchor::End);
                    free = y + line_h(px) * 0.4;
                }
                if last.saturating_add(1) < shown.end && y1 - y0 > px * 0.5 {
                    cv.line(x0, y1, plot, y1, ctx.grid, 1.0, None);
                }
            }
            x1 = x0;
        }
    }

    /// Draws the outer rows from `top` down, for the categories `shown`, each `step` wide and centred at
    /// `x_of`; the lines that part two members go up to `plot`, the foot of the plot.
    pub fn draw(
        &self,
        cv: &mut Canvas,
        ctx: &Ctx<'_>,
        shown: &std::ops::Range<usize>,
        (step, px, ink): (f32, f32, Rgb),
        x_of: &dyn Fn(usize) -> f32,
        (top, plot): (f32, f32),
    ) {
        let high = line_h(px) * ROW;
        for (row, paths) in self.outer.iter().enumerate() {
            let y = top + row as f32 * high;
            for (from, last) in runs(paths, shown) {
                let (x0, x1) = (x_of(from) - step / 2.0, x_of(last) + step / 2.0);
                let name = paths.get(from).and_then(|p| p.first()).map_or("", String::as_str);
                let t = fit(ctx, name, x1 - x0 - px * 0.4, px);
                tx(
                    cv,
                    ctx,
                    (x0 + x1) / 2.0,
                    y + high / 2.0,
                    &t,
                    px,
                    ink,
                    Anchor::Middle,
                );
                if last.saturating_add(1) < shown.end {
                    cv.line(x1, plot, x1, y + high, ctx.grid, 1.0, None);
                }
            }
        }
    }
}

/// The first and the last category of each member of a level, among those `shown`.
fn runs(paths: &[Vec<String>], shown: &std::ops::Range<usize>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = shown.start;
    while from < shown.end {
        let of = paths.get(from);
        let held = (from..shown.end).take_while(|c| paths.get(*c) == of).count();
        let last = from.saturating_add(held.saturating_sub(1));
        out.push((from, last));
        from = last.saturating_add(1);
    }
    out
}
