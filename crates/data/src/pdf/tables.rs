//! Tables found in a page, by BIcraft's own rules (`docs/formats/pdf.md`, not compared with
//! Power Query): ruled grids, where horizontal and vertical lines that cross cut the cells and
//! each glyph goes to the cell containing it; then blocks of at least two rows and two columns
//! whose cells line up in column bands; and tables that continue on the next page with the same
//! columns, joined.
//!
//! Role: detect pdf table

use super::layout::{self, Line};
use super::text::{Glyph, Rule};

/// Lines closer than this (in user space units) are one grid line, and a line ending this close
/// to another crosses it.
const TOL: f64 = 2.0;
/// Cells a ruled grid may have; a larger grid is not a table.
const MAX_GRID_CELLS: usize = 1 << 16;
/// Columns an aligned table may have; a row with more cells starts no table.
const MAX_COLUMNS: usize = 256;
/// Rows of an aligned table are at most this many font sizes apart.
const ROW_GAP: f64 = 2.5;

/// A table found in a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The last page the table is on (from 1).
    pub page: usize,
    /// Its rows, each as wide as the table (`None`: an empty cell).
    pub rows: Vec<Vec<Option<String>>>,
    /// Its columns' horizontal extents, left to right.
    bands: Vec<(f64, f64)>,
}

/// The tables of page `page`, top to bottom: ruled grids first claim the text inside them, then
/// the rest of the text gives the aligned tables.
pub(crate) fn find(page: usize, glyphs: &[Glyph], rules: &[Rule]) -> Vec<Table> {
    let mut found: Vec<(f64, Table)> = Vec::new();
    let mut claimed = vec![false; glyphs.len()];
    for (ys, xs) in grids(rules) {
        if let Some(t) = ruled(page, &ys, &xs, glyphs, &mut claimed) {
            found.push((ys.first().copied().unwrap_or(0.0), t));
        }
    }
    let rest: Vec<&Glyph> = glyphs
        .iter()
        .zip(&claimed)
        .filter(|(_, c)| !**c)
        .map(|(g, _)| g)
        .collect();
    found.extend(aligned(page, layout::lines(rest)));
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.into_iter().map(|(_, t)| t).collect()
}

/// The pages' tables in order; with `multi`, a page's first table continues the previous page's
/// last one when they have as many columns and their columns overlap, a repeated first row
/// (a header printed again) dropped.
pub(crate) fn join(tables: Vec<Table>, multi: bool) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    for mut t in tables {
        if multi
            && let Some(last) = out.last_mut()
            && last.page.checked_add(1) == Some(t.page)
            && same_columns(&last.bands, &t.bands)
        {
            if !t.rows.is_empty() && t.rows.first() == last.rows.first() {
                t.rows.remove(0);
            }
            last.rows.append(&mut t.rows);
            last.page = t.page;
            continue;
        }
        out.push(t);
    }
    out
}

fn same_columns(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.0 <= q.1 && q.0 <= p.1)
}

/// The ruled grids the lines draw: for each group of horizontal and vertical lines that cross,
/// its rows' edges top to bottom and its columns' edges left to right, when it has at least two
/// rows and two columns and at most [`MAX_GRID_CELLS`] cells.
fn grids(rules: &[Rule]) -> Vec<(Vec<f64>, Vec<f64>)> {
    // horizontal lines as (y, x0, x1), vertical ones as (x, y0, y1)
    let mut hs = Vec::new();
    let mut vs = Vec::new();
    for r in rules {
        if (r.y1 - r.y0).abs() <= (r.x1 - r.x0).abs() {
            hs.push((r.y0, r.x0.min(r.x1), r.x0.max(r.x1)));
        } else {
            vs.push((r.x0, r.y0.min(r.y1), r.y0.max(r.y1)));
        }
    }
    let mut parent: Vec<usize> = (0..hs.len() + vs.len()).collect();
    for (i, h) in hs.iter().enumerate() {
        for (j, v) in vs.iter().enumerate() {
            let crosses = v.0 >= h.1 - TOL && v.0 <= h.2 + TOL && h.0 >= v.1 - TOL && h.0 <= v.2 + TOL;
            if crosses {
                let (a, b) = (root(&mut parent, i), root(&mut parent, hs.len() + j));
                if let Some(p) = parent.get_mut(a) {
                    *p = b;
                }
            }
        }
    }
    // each group's row and column edges, indexed by its root
    let mut groups: Vec<(Vec<f64>, Vec<f64>)> = vec![(Vec::new(), Vec::new()); parent.len()];
    for i in 0..parent.len() {
        let r = root(&mut parent, i);
        if let Some(g) = groups.get_mut(r) {
            match (hs.get(i), i.checked_sub(hs.len()).and_then(|j| vs.get(j))) {
                (Some(h), _) => g.0.push(h.0),
                (None, Some(v)) => g.1.push(v.0),
                _ => {}
            }
        }
    }
    groups
        .into_iter()
        .filter_map(|(ys, xs)| {
            let mut ys = cluster(ys);
            ys.reverse();
            let xs = cluster(xs);
            let cells = ys.len().checked_sub(1)?.checked_mul(xs.len().checked_sub(1)?)?;
            (ys.len() >= 3 && xs.len() >= 3 && cells <= MAX_GRID_CELLS).then_some((ys, xs))
        })
        .collect()
}

/// The root of `i`'s group, halving the path on the way.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = up;
    }
    i
}

/// The positions, ascending, with those closer than [`TOL`] to the previous one merged into
/// their mean.
fn cluster(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    let mut out: Vec<(f64, f64, f64)> = Vec::new(); // (sum, count, last)
    for x in v {
        match out.last_mut() {
            Some(c) if x - c.2 <= TOL => {
                c.0 += x;
                c.1 += 1.0;
                c.2 = x;
            }
            _ => out.push((x, 1.0, x)),
        }
    }
    out.into_iter().map(|(sum, n, _)| sum / n).collect()
}

/// The grid with row edges `ys` (top to bottom) and column edges `xs` (left to right) as a table
/// of the glyphs inside it, each in the cell containing its middle; a grid without text is not a
/// table. The glyphs placed are marked in `claimed`.
fn ruled(page: usize, ys: &[f64], xs: &[f64], glyphs: &[Glyph], claimed: &mut [bool]) -> Option<Table> {
    let (top, bottom) = (*ys.first()?, *ys.last()?);
    let (left, right) = (*xs.first()?, *xs.last()?);
    let (rows, cols) = (ys.len().checked_sub(1)?, xs.len().checked_sub(1)?);
    let mut cells: Vec<Vec<&Glyph>> = vec![Vec::new(); rows.checked_mul(cols)?];
    let mut any = false;
    for (g, taken) in glyphs.iter().zip(claimed.iter_mut()) {
        let (cx, cy) = ((g.x0 + g.x1) / 2.0, g.y + 0.3 * g.size);
        if *taken || cx < left || cx > right || cy < bottom || cy > top {
            continue;
        }
        let r = ys
            .iter()
            .skip(1)
            .position(|&y| cy >= y)
            .unwrap_or(rows.saturating_sub(1));
        let c = xs
            .iter()
            .skip(1)
            .position(|&x| cx <= x)
            .unwrap_or(cols.saturating_sub(1));
        if let Some(cell) = r
            .checked_mul(cols)
            .and_then(|i| i.checked_add(c))
            .and_then(|i| cells.get_mut(i))
        {
            cell.push(g);
            *taken = true;
            any = true;
        }
    }
    if !any {
        return None;
    }
    let mut out = Vec::with_capacity(rows);
    let mut it = cells.into_iter();
    for _ in 0..rows {
        let row = it
            .by_ref()
            .take(cols)
            .map(|cell| {
                let words: Vec<String> = layout::lines(cell)
                    .into_iter()
                    .flat_map(|l| l.cells.into_iter().map(|c| c.text))
                    .collect();
                (!words.is_empty()).then(|| words.join(" "))
            })
            .collect();
        out.push(row);
    }
    Some(Table {
        page,
        rows: out,
        bands: xs
            .windows(2)
            .filter_map(|w| Some((*w.first()?, *w.get(1)?)))
            .collect(),
    })
}

/// Blocks of consecutive rows, at most [`ROW_GAP`] font sizes apart, whose cells line up: a
/// block starts at a row of two cells or more, whose cells are its first column bands; a row of
/// several cells continues it when each cell overlaps at most one band and no two cells the same
/// one (bands widen to the cells, new bands start for cells beside them, and bands must not come
/// to overlap); a row of one cell continues it when the cell overlaps exactly one band, but such
/// rows at the block's end are left out. A block of two rows and two columns or more is a table.
fn aligned(page: usize, lines: Vec<Line>) -> Vec<(f64, Table)> {
    let mut out = Vec::new();
    let mut block: Vec<Line> = Vec::new();
    let mut bands: Vec<(f64, f64)> = Vec::new();
    for line in lines {
        let near = block
            .last()
            .is_some_and(|p| p.y - line.y <= ROW_GAP * p.size.max(line.size));
        if near && extend(&mut bands, &line) {
            block.push(line);
            continue;
        }
        finish(page, std::mem::take(&mut block), &bands, &mut out);
        bands.clear();
        if (2..=MAX_COLUMNS).contains(&line.cells.len()) {
            bands = line.cells.iter().map(|c| (c.x0, c.x1)).collect();
            block.push(line);
        }
    }
    finish(page, block, &bands, &mut out);
    out
}

/// Whether `line` continues a block with the column bands `bands`, widening them if so.
fn extend(bands: &mut Vec<(f64, f64)>, line: &Line) -> bool {
    // the bands each cell overlaps (bands are sorted and disjoint)
    let mut hits: Vec<Option<usize>> = Vec::with_capacity(line.cells.len());
    for c in &line.cells {
        let first = bands.partition_point(|b| b.1 < c.x0);
        let overlaps = |i: usize| bands.get(i).is_some_and(|b| b.0 <= c.x1);
        if overlaps(first + 1) {
            return false;
        }
        hits.push(overlaps(first).then_some(first));
    }
    if line.cells.len() == 1 {
        return hits.first().is_some_and(Option::is_some);
    }
    if line.cells.len() > MAX_COLUMNS {
        return false;
    }
    let mut seen: Vec<usize> = hits.iter().flatten().copied().collect();
    seen.dedup();
    if seen.len() != hits.iter().flatten().count() {
        return false;
    }
    let mut next = bands.clone();
    for (c, hit) in line.cells.iter().zip(&hits) {
        match hit.and_then(|i| next.get_mut(i)) {
            Some(b) => *b = (b.0.min(c.x0), b.1.max(c.x1)),
            None => next.push((c.x0, c.x1)),
        }
    }
    next.sort_by(|a, b| a.0.total_cmp(&b.0));
    let disjoint = next.windows(2).all(|w| matches!(w, [a, b] if a.1 < b.0));
    if !disjoint || next.len() > MAX_COLUMNS {
        return false;
    }
    *bands = next;
    true
}

fn finish(page: usize, mut block: Vec<Line>, bands: &[(f64, f64)], out: &mut Vec<(f64, Table)>) {
    while block.last().is_some_and(|l| l.cells.len() < 2) {
        block.pop();
    }
    let Some(top) = block.first().map(|l| l.y) else {
        return;
    };
    if block.len() >= 2 && bands.len() >= 2 {
        out.push((
            top,
            Table {
                page,
                rows: layout::place(block, bands),
                bands: bands.to_vec(),
            },
        ));
    }
}
