//! Tables found in a page, by BIcraft's own rules (`docs/formats/pdf.md`, not compared with
//! Power Query): the ruled grids (`ruled`), then, in the text they leave, blocks of at least two
//! rows and two columns whose cells line up in column bands; and tables that continue on the next
//! page with the same columns, joined.
//!
//! Role: detect pdf table

use super::layout::{self, Line};
use super::ruled::Stroke;
use super::turn::Upright;
use super::{Page, R, ruled};

/// Columns an aligned table may have; a row with more cells starts no table.
const MAX_COLUMNS: usize = 256;
/// Rows of an aligned table are at most this many font sizes apart,
const ROW_GAP: f64 = 2.5;
/// or this many with a line between them.
const RULED_ROW_GAP: f64 = 6.0;
/// A line of running text covers at least this share of its column.
const PROSE_FILL: f64 = 0.7;

/// A table found in a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The last page the table is on (from 1).
    pub page: usize,
    /// Its rows, each as wide as the table (`None`: an empty cell).
    pub rows: Vec<Vec<Option<String>>>,
    /// Its columns' horizontal extents, left to right.
    pub(crate) bands: Vec<(f64, f64)>,
}

/// What a page gives: its tables, top to bottom, and a single ruled row above them all, which is
/// no table by itself but may continue the page before.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Found {
    pub(crate) tables: Vec<Table>,
    pub(crate) lead: Option<Table>,
}

/// The tables of page `page`: ruled grids first claim the text inside them, then the rest of the
/// text gives the aligned tables. `enforce`: lines are the only cell boundaries of a grid.
pub(crate) fn find(
    page: usize,
    text: &Upright,
    enforce: bool,
    tick: &mut dyn FnMut(usize) -> R<()>,
) -> R<Found> {
    let (hs, vs) = ruled::strokes(&text.rules);
    let grids = ruled::find(page, text, (&hs, &vs), enforce, tick)?;
    let mut found = grids.tables;
    found.extend(aligned(page, layout::lines(grids.rest), &hs));
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let lead = grids
        .single
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(_, bottom, _)| found.first().is_none_or(|(top, _)| top < bottom));
    Ok(Found {
        tables: found.into_iter().map(|(_, t)| t).collect(),
        lead: lead.map(|(_, _, t)| t),
    })
}

/// The pages' tables in order; with `multi`, a page's first table continues the previous page's
/// last one when they have as many columns and their columns overlap, a repeated first row
/// (a header printed again) dropped; so does a single ruled row at its top, when the columns are
/// the same.
pub(crate) fn join(pages: &[Page], multi: bool) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    for page in pages {
        let lead = page.lead.iter().filter(|_| multi).map(|t| (t, true));
        let tables = page.tables.iter().map(|t| (t, false));
        for (t, lead) in lead.chain(tables) {
            let continued = out.last_mut().filter(|last| {
                multi
                    && last.page.checked_add(1) == Some(t.page)
                    && match lead {
                        true => same_edges(&last.bands, &t.bands),
                        false => same_columns(&last.bands, &t.bands),
                    }
            });
            match continued {
                Some(last) => {
                    let again = usize::from(t.rows.first() == last.rows.first());
                    last.rows.extend(t.rows.iter().skip(again).cloned());
                    last.page = t.page;
                }
                None if lead => {}
                None => out.push(t.clone()),
            }
        }
    }
    out
}

/// Whether two tables' columns have the same edges.
fn same_edges(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= ruled::TOL;
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| near(p.0, q.0) && near(p.1, q.1))
}

fn same_columns(a: &[(f64, f64)], b: &[(f64, f64)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.0 <= q.1 && q.0 <= p.1)
}

/// Blocks of consecutive rows whose cells line up, each at most [`ROW_GAP`] font sizes below the
/// one before, or [`RULED_ROW_GAP`] with one of the horizontal lines `hs` between them: a
/// block starts at a row of two cells or more, whose cells are its first column bands; a row of
/// several cells continues it when each cell overlaps at most one band and no two cells the same
/// one (bands widen to the cells, new bands start for cells beside them, and bands must not come
/// to overlap); a row of one cell continues it when the cell overlaps exactly one band, but such
/// rows at the block's end are left out. A block of two rows and two columns or more is a table.
fn aligned(page: usize, lines: Vec<Line>, hs: &[Stroke]) -> Vec<(f64, Table)> {
    let mut out = Vec::new();
    let mut block: Vec<Line> = Vec::new();
    let mut bands: Vec<(f64, f64)> = Vec::new();
    for line in lines {
        let near = block.last().is_some_and(|p| {
            let gap = (p.y - line.y) / p.size.max(line.size).max(f64::MIN_POSITIVE);
            gap <= ROW_GAP || (gap <= RULED_ROW_GAP && ruled_between(p, &line, hs))
        });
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

/// Whether one horizontal line, or two close together, runs between two rows of text, `above` and
/// `below`, along both; more are the scale of a chart.
fn ruled_between(above: &Line, below: &Line, hs: &[Stroke]) -> bool {
    let cells = || above.cells.iter().chain(&below.cells);
    let left = cells().map(|c| c.x0).fold(f64::INFINITY, f64::min);
    let right = cells().map(|c| c.x1).fold(f64::NEG_INFINITY, f64::max);
    let from = hs.partition_point(|h| h.0 <= below.y);
    let mut between = hs
        .iter()
        .skip(from)
        .take_while(|h| h.0 < above.y)
        .filter(|h| h.1 <= left + ruled::TOL && h.2 >= right - ruled::TOL)
        .map(|h| h.0);
    match between.next() {
        Some(first) => between.all(|y| y - first <= 2.0 * ruled::TOL),
        None => false,
    }
}

/// Whether `line` continues a block with the column bands `bands`, widening them if so.
pub(crate) fn extend(bands: &mut Vec<(f64, f64)>, line: &Line) -> bool {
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

/// Whether a block is text set in columns, as in a newspaper, and not a table: more than half of
/// its cells are at least five words that fill their column.
fn is_prose(block: &[Line], bands: &[(f64, f64)]) -> bool {
    let cells = || block.iter().flat_map(|l| &l.cells);
    let runs_on = |c: &&layout::Cell| {
        let width = bands
            .iter()
            .find(|b| b.0 <= c.x0 && c.x1 <= b.1)
            .map_or(f64::INFINITY, |b| b.1 - b.0);
        c.x1 - c.x0 >= PROSE_FILL * width && c.text.split(' ').count() >= 5
    };
    cells().filter(runs_on).count() * 2 > cells().count()
}

fn finish(page: usize, mut block: Vec<Line>, bands: &[(f64, f64)], out: &mut Vec<(f64, Table)>) {
    while block.last().is_some_and(|l| l.cells.len() < 2) {
        block.pop();
    }
    let Some(top) = block.first().map(|l| l.y) else {
        return;
    };
    if block.len() >= 2 && bands.len() >= 2 && !is_prose(&block, bands) {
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
