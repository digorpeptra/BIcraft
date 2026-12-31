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
/// or this many when they follow one another at the same distance, each with as many cells.
const FAR_ROW_GAP: f64 = 6.0;
/// The lines of one cell are at most this many font sizes apart.
const CLOSE_LINE: f64 = 1.5;
/// Distances that differ by less than this share are the same,
const SAME_GAP: f64 = 0.1;
/// and the lines of one cell are closer than its rows by at least this much.
const LINE_GAP: f64 = 1.3;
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
    /// Lines are drawn around its cells.
    pub(crate) ruled: bool,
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
    let lines = layout::lines(grids.rest);
    let alone = alone(page, &lines);
    found.extend(aligned(page, lines, &hs));
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let lead = grids
        .single
        .into_iter()
        .chain(alone)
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
                        true if t.ruled => same_edges(&last.bands, &t.bands),
                        true => same_columns(&last.bands, &t.bands) && same_kinds(last, t),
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

/// The first line of a page as a row that may end the table of the page before, when it has three cells or
/// more and no line is near it.
fn alone(page: usize, lines: &[Line]) -> Option<(f64, f64, Table)> {
    let first = lines
        .first()
        .filter(|l| (3..=MAX_COLUMNS).contains(&l.cells.len()))?;
    if lines.get(1).is_some_and(|l| gap(first, l) <= ROW_GAP) {
        return None;
    }
    let table = Table {
        page,
        rows: vec![first.cells.iter().map(|c| Some(c.text.clone())).collect()],
        bands: first.cells.iter().map(|c| (c.x0, c.x1)).collect(),
        ruled: false,
    };
    Some((first.y, first.y, table))
}

/// Whether the row of `t` has a number wherever the rows of `last` under the first have one, in one column at
/// least: the running title of a page does not.
fn same_kinds(last: &Table, t: &Table) -> bool {
    let row = t.rows.first().map(Vec::as_slice).unwrap_or_default();
    let mut some = false;
    for (i, cell) in row.iter().enumerate() {
        let mut above = last
            .rows
            .iter()
            .skip(1)
            .filter_map(|r| r.get(i)?.as_deref())
            .peekable();
        if above.peek().is_some() && above.all(is_number) {
            some = true;
            if !cell.as_deref().is_some_and(is_number) {
                return false;
            }
        }
    }
    some
}

/// Whether a text is a number, whatever the country that wrote it.
fn is_number(t: &str) -> bool {
    t.contains(|c: char| c.is_ascii_digit())
        && !t.contains(|c: char| c.is_alphabetic())
        && !t.contains(['/', ':'])
}

/// How many font sizes the line `b` is under `a`.
fn gap(a: &Line, b: &Line) -> f64 {
    (a.y - b.y) / a.size.max(b.size).max(f64::MIN_POSITIVE)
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
    let regular = regular(&lines);
    for (i, line) in lines.into_iter().enumerate() {
        let near = block.last().is_some_and(|p| {
            let gap = gap(p, &line);
            gap <= ROW_GAP
                || (gap <= RULED_ROW_GAP && ruled_between(p, &line, hs))
                || (gap <= FAR_ROW_GAP && regular.get(i) == Some(&true))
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

/// Whether each line follows the one above it in a table set wide: as many cells in the first line of each row, and
/// one distance between the rows, over three rows of three cells or more, or over four of two, which may be anything
/// else. The lines close under the first one of a row, with fewer cells and no number, are its own.
fn regular(lines: &[Line]) -> Vec<bool> {
    let mut heads: Vec<usize> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let above = i.checked_sub(1).and_then(|b| lines.get(b));
        let first = heads.last().and_then(|h| lines.get(*h));
        let goes_on = above.is_some_and(|a| gap(a, l) <= CLOSE_LINE)
            && first.is_some_and(|f| l.cells.len() < f.cells.len())
            && !l.cells.iter().any(|c| is_number(&c.text));
        if !goes_on {
            heads.push(i);
        }
    }
    // how far the row `r` is from the last line of the one above it
    let alike = |r: usize| -> Option<f64> {
        let (before, at) = (*heads.get(r.checked_sub(1)?)?, *heads.get(r)?);
        let (a, b) = (lines.get(before)?, lines.get(at)?);
        let last = lines.get(at.checked_sub(1)?)?;
        (a.cells.len() > 1 && a.cells.len() == b.cells.len()).then(|| gap(last, b))
    };
    let mut out = vec![false; lines.len()];
    let mut from = 1;
    while from < heads.len() {
        let mut to = from + 1;
        if let Some(first) = alike(from) {
            let same = |g: f64| (first - g).abs() <= SAME_GAP * first.max(g);
            while alike(to).is_some_and(same) {
                to += 1;
            }
            let wide = heads
                .get(from)
                .and_then(|h| lines.get(*h))
                .is_some_and(|l| l.cells.len() > 2);
            if to - from >= if wide { 2 } else { 3 } {
                for h in heads.iter().take(to).skip(from) {
                    if let Some(r) = out.get_mut(*h) {
                        *r = true;
                    }
                }
            }
        }
        from = to;
    }
    out
}

/// The lines of a block that go on in the cells above them joined to these: they are closer to the line above
/// than the rows are to one another, leave a column empty, start no column that the line above has empty, and
/// hold no number.
fn unwrapped(block: &mut Vec<Line>, bands: &[(f64, f64)]) {
    let gaps: Vec<f64> = block
        .windows(2)
        .map(|w| match w {
            [a, b] => gap(a, b),
            _ => 0.0,
        })
        .collect();
    let least = gaps.iter().copied().fold(f64::INFINITY, f64::min);
    let close = |g: f64| g <= least * (1.0 + SAME_GAP);
    if least <= 0.0
        || gaps.iter().all(|g| close(*g))
        || gaps.iter().any(|g| !close(*g) && *g < least * LINE_GAP)
    {
        return;
    }
    let band = |c: &layout::Cell| bands.iter().position(|b| b.0 <= c.x1 && c.x0 <= b.1);
    let mut filled: Vec<Option<usize>> = Vec::new();
    for (i, l) in block.iter().enumerate() {
        let on = i
            .checked_sub(1)
            .and_then(|b| gaps.get(b))
            .is_some_and(|g| close(*g));
        if on {
            let goes_on = |c: &layout::Cell| filled.contains(&band(c)) && !is_number(&c.text);
            if l.cells.len() >= bands.len() || !l.cells.iter().all(goes_on) {
                return;
            }
        } else {
            filled = l.cells.iter().map(band).collect();
        }
    }
    let mut out: Vec<Line> = Vec::with_capacity(block.len());
    for (i, l) in std::mem::take(block).into_iter().enumerate() {
        let on = i
            .checked_sub(1)
            .and_then(|b| gaps.get(b))
            .is_some_and(|g| close(*g));
        match out.last_mut().filter(|_| on) {
            Some(row) => {
                for c in l.cells {
                    let of = band(&c);
                    if let Some(to) = row.cells.iter_mut().find(|x| band(x) == of) {
                        to.text.push(' ');
                        to.text.push_str(&c.text);
                        (to.x0, to.x1) = (to.x0.min(c.x0), to.x1.max(c.x1));
                    }
                }
            }
            None => out.push(l),
        }
    }
    *block = out;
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
    unwrapped(&mut block, bands);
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
                ruled: false,
            },
        ));
    }
}
