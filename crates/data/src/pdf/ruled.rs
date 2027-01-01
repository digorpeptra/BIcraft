//! Ruled tables in a page, by BIcraft's own rules (`docs/formats/pdf.md`, not compared with Power
//! Query): the grids that crossing lines draw, which of their cells are merged, the rows and
//! columns the lines leave out, and the text of each cell.
//!
//! Role: find pdf table

use std::collections::{BTreeMap, BTreeSet};

use super::R;
use super::layout::{self, Line};
use super::tables::{Table, extend};
use super::text::Rule;
use super::turn::{Glyph, Turned, Upright, turned_lines};

/// Lines closer than this (in user space units) are one grid line, and a line ending this close
/// to another crosses it.
pub(crate) const TOL: f64 = 2.0;
/// Lines whose positions differ by at most this continue one another, less than [`TOL`] apart.
const SAME_LINE: f64 = 0.5;
/// Lines of a page once joined; the grids of a page with more are not looked for.
const MAX_LINES: usize = 4096;
/// Cells a ruled grid may have; a larger grid is not a table.
const MAX_GRID_CELLS: usize = 1 << 16;
/// Lines that run at least this far past the outermost line across them close a row or a column.
const PAST: f64 = 4.0;
/// A cell's side is drawn, and an edge is a main one, when lines cover at least this share of it.
const DRAWN: f64 = 0.5;
/// A grid with at least this share of its cells' sides drawn is ruled throughout: no line of a row
/// is left out, but inside merged cells.
const THROUGHOUT: f64 = 0.7;
/// A merged cell's lines of text are closer to each other than this share of its rows' height.
const ROW_PITCH: f64 = 0.9;

/// A line along one axis: its position across that axis, then its extent.
pub(crate) type Stroke = (f64, f64, f64);

/// The edges of a grid along one axis, ascending.
struct Edges {
    at: Vec<f64>,
    /// For each edge, whether each cell beside it, along the other axis, has that side drawn.
    drawn: Vec<Vec<bool>>,
    /// Whether the edge is a main one.
    main: Vec<bool>,
}

/// A grid that crossing lines draw: `rows` are the edges between rows, bottom to top; `cols`
/// between columns, left to right.
struct Grid {
    rows: Edges,
    cols: Edges,
}

/// What the lines of a page give: its ruled tables with their tops, the grids of one row, which
/// may continue the page before, and the glyphs no table holds.
pub(crate) struct Ruled<'g> {
    pub(crate) tables: Vec<(f64, Table)>,
    /// The top and the bottom of each, and its row.
    pub(crate) single: Vec<(f64, f64, Table)>,
    pub(crate) rest: Vec<&'g Glyph>,
}

/// The ruled tables of a page whose lines are `hs` and `vs` ([`strokes`]). `enforce`: lines are the
/// only cell boundaries (`EnforceBorderLines`). `tick` counts work.
pub(crate) fn find<'g>(
    page: usize,
    text: &'g Upright,
    (hs, vs): (&[Stroke], &[Stroke]),
    enforce: bool,
    tick: &mut dyn FnMut(usize) -> R<()>,
) -> R<Ruled<'g>> {
    let (mut tables, mut single) = (Vec::new(), Vec::new());
    // glyphs from the bottom up, and whether a table holds them
    let mut heights: Vec<(f64, &Glyph)> = text.glyphs.iter().map(|g| (g.middle().1, g)).collect();
    heights.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut claimed = vec![false; heights.len()];
    for mut grid in grids(hs, vs, &heights, tick)? {
        if !enforce {
            grid.add_open_rows(&heights);
        }
        let (Some(&bottom), Some(&top)) = (grid.rows.at.first(), grid.rows.at.last()) else {
            continue;
        };
        let from = heights.partition_point(|h| h.0 < bottom);
        let near = heights.iter().enumerate().skip(from);
        let held: Vec<(usize, &Glyph)> = near
            .take_while(|(_, h)| h.0 <= top)
            .filter(|(i, h)| !claimed.get(*i).is_some_and(|c| *c) && grid.cell(h.1.middle()).is_some())
            .map(|(i, h)| (i, h.1))
            .collect();
        tick(held.len() + text.turned.len() / 16 + 1)?;
        let glyphs: Vec<&Glyph> = held.iter().map(|(_, g)| *g).collect();
        let turned: Vec<&Turned> = text
            .turned
            .iter()
            .filter(|t| t.upright_or_side() && grid.cell(t.middle).is_some())
            .collect();
        let Some(table) = grid.table(page, &glyphs, &turned, enforce) else {
            continue;
        };
        if table.rows.len() < 2 {
            single.push((top, bottom, table));
            continue;
        }
        for (i, _) in held {
            if let Some(c) = claimed.get_mut(i) {
                *c = true;
            }
        }
        tables.push((top, table));
    }
    let left = heights.into_iter().zip(claimed).filter(|(_, c)| !c);
    Ok(Ruled {
        tables,
        single,
        rest: left.map(|((_, g), _)| g).collect(),
    })
}

/// The lines of a page along each axis, those that continue one another made one: horizontal ones
/// (their height, then their ends), bottom to top, and vertical ones (their place, then their
/// ends), left to right. None when the page draws too many.
pub(crate) fn strokes(rules: &[Rule]) -> (Vec<Stroke>, Vec<Stroke>) {
    let mut hs: Vec<Stroke> = Vec::new();
    let mut vs: Vec<Stroke> = Vec::new();
    for r in rules {
        if (r.y1 - r.y0).abs() <= (r.x1 - r.x0).abs() {
            hs.push((r.y0, r.x0.min(r.x1), r.x0.max(r.x1)));
        } else {
            vs.push((r.x0, r.y0.min(r.y1), r.y0.max(r.y1)));
        }
    }
    let (hs, vs) = (joined(hs), joined(vs));
    match hs.len() + vs.len() {
        0..=MAX_LINES => (hs, vs),
        _ => (Vec::new(), Vec::new()),
    }
}

/// The grids the lines draw: one for each group of horizontal and vertical lines that cross, with
/// the horizontal lines that go on from them, as long as they are, one line of text apart.
fn grids(
    hs: &[Stroke],
    vs: &[Stroke],
    heights: &[(f64, &Glyph)],
    tick: &mut dyn FnMut(usize) -> R<()>,
) -> R<Vec<Grid>> {
    tick(hs.len() * vs.len() / 64)?;
    let mut groups = Groups::new(hs.len() + vs.len());
    for (i, h) in hs.iter().enumerate() {
        for (j, v) in vs.iter().enumerate() {
            if v.0 >= h.1 - TOL && v.0 <= h.2 + TOL && h.0 >= v.1 - TOL && h.0 <= v.2 + TOL {
                groups.join(i, hs.len() + j);
            }
        }
    }
    for (a, b) in rows_of_text(hs, heights, tick)? {
        groups.join(a, b);
    }
    let mut by_root: BTreeMap<usize, (Vec<Stroke>, Vec<Stroke>)> = BTreeMap::new();
    for (i, h) in hs.iter().enumerate() {
        by_root.entry(groups.root(i)).or_default().0.push(*h);
    }
    for (j, v) in vs.iter().enumerate() {
        by_root.entry(groups.root(hs.len() + j)).or_default().1.push(*v);
    }
    Ok(by_root
        .into_values()
        .filter(|(h, v)| !h.is_empty() && !v.is_empty())
        .filter_map(|(h, v)| Grid::new(&h, &v))
        .collect())
}

/// The pairs of neighbouring horizontal strokes, among those that start and end at the same
/// places, that have one line of text between them: a table's rows without lines between columns.
fn rows_of_text(
    hs: &[Stroke],
    heights: &[(f64, &Glyph)],
    tick: &mut dyn FnMut(usize) -> R<()>,
) -> R<Vec<(usize, usize)>> {
    let at = |i: usize| hs.get(i).copied().unwrap_or_default();
    let stacks = alike((0..hs.len()).collect(), |i| at(i).1)
        .into_iter()
        .flat_map(|starts| alike(starts, |i| at(i).2));
    let mut out = Vec::new();
    for mut stack in stacks {
        let (_, left, right) = stack.first().map_or((0.0, 0.0, 0.0), |i| at(*i));
        stack.sort_by(|a, b| at(*a).0.total_cmp(&at(*b).0));
        for w in stack.windows(2) {
            let [a, b] = w else { continue };
            let (lo, hi) = (at(*a).0, at(*b).0);
            if hi - lo <= TOL {
                out.push((*a, *b));
                continue;
            }
            let between = at_heights(heights, lo, hi);
            tick(between.len() / 16 + 1)?;
            if layout::baselines(text_in(between, left, right)).len() == 1 {
                out.push((*a, *b));
            }
        }
    }
    Ok(out)
}

/// The glyphs with their middles between two heights; `heights` are the page's, bottom up.
fn at_heights<'h, 'g>(heights: &'h [(f64, &'g Glyph)], bottom: f64, top: f64) -> &'h [(f64, &'g Glyph)] {
    let from = heights.partition_point(|h| h.0 <= bottom);
    let to = heights.partition_point(|h| h.0 < top);
    heights.get(from..to).unwrap_or_default()
}

/// The visible ones with their middles between two sides.
fn text_in<'g>(heights: &[(f64, &'g Glyph)], left: f64, right: f64) -> Vec<&'g Glyph> {
    heights
        .iter()
        .map(|h| h.1)
        .filter(|g| {
            let x = g.middle().0;
            left <= x && x <= right && !g.is_blank()
        })
        .collect()
}

/// The items in groups whose `key`s are within [`TOL`] of the group's first.
fn alike(mut items: Vec<usize>, key: impl Fn(usize) -> f64) -> Vec<Vec<usize>> {
    items.sort_by(|a, b| key(*a).total_cmp(&key(*b)));
    let mut out: Vec<Vec<usize>> = Vec::new();
    for i in items {
        match out.last_mut() {
            Some(g) if g.first().is_some_and(|f| key(i) - key(*f) <= TOL) => g.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

/// The strokes, those that touch along one line made one.
fn joined(mut strokes: Vec<Stroke>) -> Vec<Stroke> {
    strokes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Stroke> = Vec::new();
    let mut rest = strokes.as_mut_slice();
    while let Some(first) = rest.first().map(|s| s.0) {
        let n = rest.partition_point(|s| s.0 - first <= SAME_LINE);
        let (line, after) = rest.split_at_mut(n.max(1));
        line.sort_by(|a, b| a.1.total_cmp(&b.1));
        let from = out.len();
        for s in line.iter() {
            match out.get_mut(from..).and_then(<[Stroke]>::last_mut) {
                Some(l) if s.1 <= l.2 + TOL => l.2 = l.2.max(s.2),
                _ => out.push((first, s.1, s.2)),
            }
        }
        rest = after;
    }
    out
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

/// The position of `at` (ascending) nearest to `x`.
fn nearest(at: &[f64], x: f64) -> Option<usize> {
    let i = at.partition_point(|e| *e < x);
    [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|k| Some((k, (at.get(k)? - x).abs())))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// The band of `edges` (ascending) that holds `x`.
fn band(edges: &[f64], x: f64) -> Option<usize> {
    let i = edges.partition_point(|e| *e < x);
    if x == *edges.first()? {
        return Some(0);
    }
    (i < edges.len()).then(|| i.checked_sub(1)).flatten()
}

impl Edges {
    /// The edges `strokes` draw, closed by the ends of the lines across them (`across`) when at
    /// least half of these run past the outermost edge.
    fn at(strokes: &[Stroke], across: &[Stroke]) -> Vec<f64> {
        let mut at = cluster(strokes.iter().map(|s| s.0).collect());
        let (Some(&low), Some(&high)) = (at.first(), at.last()) else {
            return at;
        };
        // the whole extent of each line across, whatever strokes draw it
        let lines = cluster(across.iter().map(|s| s.0).collect());
        let mut extents = vec![(f64::INFINITY, f64::NEG_INFINITY); lines.len()];
        for s in across {
            if let Some(e) = nearest(&lines, s.0).and_then(|i| extents.get_mut(i)) {
                *e = (e.0.min(s.1), e.1.max(s.2));
            }
        }
        // the least far of the ends past it, when enough run past it
        let past = |ends: Vec<f64>| {
            (ends.len() * 2 >= lines.len())
                .then(|| ends.into_iter().min_by(f64::total_cmp))
                .flatten()
        };
        let far = |d: &f64| *d >= PAST;
        let below = past(extents.iter().map(|e| low - e.0).filter(far).collect());
        let above = past(extents.iter().map(|e| e.1 - high).filter(far).collect());
        if let Some(d) = below {
            at.insert(0, low - d);
        }
        if let Some(d) = above {
            at.push(high + d);
        }
        at
    }

    /// The edges `at`, which `strokes` draw along the cells between the edges `cells`.
    fn new(at: Vec<f64>, strokes: &[Stroke], cells: &[f64]) -> Edges {
        let mut along: Vec<Vec<(f64, f64)>> = vec![Vec::new(); at.len()];
        for s in strokes {
            if let Some(a) = nearest(&at, s.0).and_then(|k| along.get_mut(k)) {
                a.push((s.1, s.2));
            }
        }
        let total = cells.last().copied().unwrap_or(0.0) - cells.first().copied().unwrap_or(0.0);
        let mut out = Edges {
            at,
            drawn: Vec::new(),
            main: Vec::new(),
        };
        for spans in along {
            let covered = covered(spans, cells);
            let sides: Vec<(bool, f64)> = cells
                .windows(2)
                .zip(covered)
                .filter_map(|(w, c)| {
                    let len = w.get(1)? - w.first()?;
                    Some((c >= DRAWN * len, len))
                })
                .collect();
            let length: f64 = sides.iter().filter(|(d, _)| *d).map(|(_, l)| l).sum();
            out.main.push(length >= DRAWN * total);
            out.drawn.push(sides.into_iter().map(|(d, _)| d).collect());
        }
        out
    }

    fn drawn(&self, edge: usize, cell: usize) -> bool {
        self.drawn
            .get(edge)
            .and_then(|d| d.get(cell))
            .copied()
            .unwrap_or(false)
    }

    fn main(&self, edge: usize) -> bool {
        self.main.get(edge).copied().unwrap_or(false)
    }

    /// The sides between two cells: whether each is drawn.
    fn inside(&self) -> impl Iterator<Item = &bool> {
        let edges = self.drawn.len().saturating_sub(2);
        self.drawn.iter().skip(1).take(edges).flatten()
    }
}

/// How much of each band between the edges `cells` the spans cover.
fn covered(mut spans: Vec<(f64, f64)>, cells: &[f64]) -> Vec<f64> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![0.0; cells.len().saturating_sub(1)];
    let mut end = f64::NEG_INFINITY;
    for (a, b) in spans {
        // the part not covered yet
        let a = a.max(end);
        if b <= a {
            continue;
        }
        end = b;
        let from = cells.partition_point(|e| *e <= a).saturating_sub(1);
        for (w, c) in cells.windows(2).zip(out.iter_mut()).skip(from) {
            let [lo, hi] = w else { break };
            if *lo >= b {
                break;
            }
            *c += (hi.min(b) - lo.max(a)).max(0.0);
        }
    }
    out
}

/// A row or a column of the table: the ruled one it is in, and its extent.
#[derive(Clone, Copy)]
struct Part {
    ruled: usize,
    lo: f64,
    hi: f64,
}

/// The parts between the edges `at` (ascending), cut again at `more` inside each.
fn parts(at: &[f64], more: &BTreeMap<usize, Vec<f64>>) -> Vec<Part> {
    let mut out = Vec::new();
    for (ruled, w) in at.windows(2).enumerate() {
        let [lo, hi] = w else { continue };
        let mut from = *lo;
        for &cut in more.get(&ruled).into_iter().flatten() {
            out.push(Part {
                ruled,
                lo: from,
                hi: cut,
            });
            from = cut;
        }
        out.push(Part {
            ruled,
            lo: from,
            hi: *hi,
        });
    }
    out
}

/// The edges of consecutive parts, ascending.
fn edges_of(parts: &[Part]) -> Vec<f64> {
    let first = parts.first().map(|p| p.lo);
    first.into_iter().chain(parts.iter().map(|p| p.hi)).collect()
}

impl Grid {
    fn new(hs: &[Stroke], vs: &[Stroke]) -> Option<Grid> {
        let (ys, xs) = (Edges::at(hs, vs), Edges::at(vs, hs));
        // lines around rows alone cut no column: they are the aligned text's evidence
        let cells = ys.len().checked_sub(1)?.checked_mul(xs.len().checked_sub(1)?)?;
        if xs.len() < 3 || !(1..=MAX_GRID_CELLS).contains(&cells) {
            return None;
        }
        let mut grid = Grid {
            rows: Edges::new(ys.clone(), hs, &xs),
            cols: Edges::new(xs, vs, &ys),
        };
        let sides = || grid.rows.inside().chain(grid.cols.inside());
        let drawn = sides().filter(|d| **d).count();
        if drawn as f64 >= THROUGHOUT * sides().count() as f64 {
            grid.rows.main.fill(true);
            grid.cols.main.fill(true);
        }
        Some(grid)
    }

    /// Adds the row of text just above the grid and the one just below it when lines leave rows out
    /// (stripes under every other row, boxes around the header only): one line of text, at most
    /// a row's height away, with cells in two columns or more, each inside one column.
    fn add_open_rows(&mut self, heights: &[(f64, &Glyph)]) {
        let sides = || self.cols.drawn.iter().filter(|e| e.contains(&true)).flatten();
        let drawn = sides().filter(|d| **d).count();
        if drawn as f64 >= THROUGHOUT * sides().count() as f64 {
            return;
        }
        let xs = self.cols.at.clone();
        let (Some(&left), Some(&right)) = (xs.first(), xs.last()) else {
            return;
        };
        for up in [true, false] {
            let n = self.rows.at.len();
            let (edge, next) = if up {
                (n.checked_sub(1), n.checked_sub(2))
            } else {
                (Some(0), Some(1))
            };
            let at = |i: Option<usize>| i.and_then(|i| self.rows.at.get(i)).copied();
            let (Some(edge_at), Some(next_at)) = (at(edge), at(next)) else {
                return;
            };
            // an edge no line draws is where the lines across end
            if !edge
                .and_then(|e| self.rows.drawn.get(e))
                .is_some_and(|d| d.contains(&true))
            {
                continue;
            }
            // a row as high as its neighbour
            let far = edge_at + (edge_at - next_at);
            let near = at_heights(heights, edge_at.min(far), edge_at.max(far));
            let lines = layout::cut_lines(text_in(near, left, right), &xs);
            let [line] = lines.as_slice() else { continue };
            let columns: Option<Vec<usize>> = line
                .cells
                .iter()
                .map(|c| band(&xs, c.x0).filter(|i| band(&xs, c.x1) == Some(*i)))
                .collect();
            let apart = columns.is_some_and(|c| c.len() > 1 && c.windows(2).all(|w| w.first() < w.last()));
            if !apart {
                continue;
            }
            let (i, cell) = if up { (n, n.saturating_sub(1)) } else { (0, 0) };
            self.rows.at.insert(i, far);
            self.rows.main.insert(i, false);
            self.rows.drawn.insert(i, vec![false; xs.len().saturating_sub(1)]);
            for sides in &mut self.cols.drawn {
                sides.insert(cell.min(sides.len()), false);
            }
        }
    }

    /// The row (bottom to top) and the column that hold a point.
    fn cell(&self, (x, y): (f64, f64)) -> Option<(usize, usize)> {
        Some((band(&self.rows.at, y)?, band(&self.cols.at, x)?))
    }

    /// The grid's table, or `None` when it is not one.
    fn table(&self, page: usize, glyphs: &[&Glyph], turned: &[&Turned], enforce: bool) -> Option<Table> {
        if !self.reads_as_table(glyphs, turned) {
            return None;
        }
        let none = BTreeMap::new();
        let cols = match enforce {
            true => parts(&self.cols.at, &none),
            false => parts(&self.cols.at, &self.hidden_columns(glyphs)),
        };
        let xs = edges_of(&cols);
        let rows = match enforce {
            true => parts(&self.rows.at, &none),
            false => parts(&self.rows.at, &self.hidden_rows(glyphs, &xs)),
        };
        let count = rows.len().checked_mul(cols.len())?;
        if cols.len() < 2 || count > MAX_GRID_CELLS {
            return None;
        }
        let sheet = Sheet {
            grid: self,
            ys: edges_of(&rows),
            xs,
            rows,
            cols,
        };
        let cells = sheet.texts(glyphs, turned, enforce);
        if cells.iter().all(Option::is_none) {
            return None;
        }
        let mut cells = cells.into_iter();
        let width = sheet.cols.len();
        let rows = sheet.rows.iter().map(|_| cells.by_ref().take(width).collect());
        let mut table: Vec<Vec<Option<String>>> = rows.collect();
        // rows were counted from the bottom
        table.reverse();
        Some(Table {
            page,
            rows: table,
            bands: sheet.cols.iter().map(|c| (c.lo, c.hi)).collect(),
            ruled: true,
        })
    }

    /// Whether a line that cuts cells runs along less than half of the grid.
    fn has_short_edges(&self) -> bool {
        [&self.rows, &self.cols]
            .iter()
            .any(|e| e.main.iter().zip(&e.drawn).any(|(m, d)| !*m && d.contains(&true)))
    }

    /// Whether the text is where a table has it, unlike the labels of a drawing: in more than half
    /// of the columns, and in two columns or more in more than half of the rows with text. With
    /// short edges, more than half of all rows have text; without, a grid whose rows have text in
    /// one same column is one too (a form left blank).
    fn reads_as_table(&self, glyphs: &[&Glyph], turned: &[&Turned]) -> bool {
        let visible = glyphs
            .iter()
            .filter(|g| !g.is_blank())
            .map(|g| g.middle())
            .chain(turned.iter().map(|t| t.middle));
        let held: BTreeSet<(usize, usize)> = visible.filter_map(|p| self.cell(p)).collect();
        let mut rows: BTreeMap<usize, usize> = BTreeMap::new();
        let mut cols: BTreeMap<usize, usize> = BTreeMap::new();
        for (r, c) in held {
            *rows.entry(r).or_default() += 1;
            *cols.entry(c).or_default() += 1;
        }
        let most = |n: usize, of: usize| n * 2 > of;
        let filled = |held: usize, edges: &Edges| most(held, edges.at.len().saturating_sub(1));
        let across = most(rows.values().filter(|n| **n > 1).count(), rows.len());
        filled(cols.len(), &self.cols)
            && match self.has_short_edges() {
                true => across && filled(rows.len(), &self.rows),
                false => across || cols.values().any(|n| most(*n, rows.len())),
            }
    }

    /// For each ruled column whose cells hold one line of text each, the positions that cut it
    /// into the columns these lines up in.
    fn hidden_columns(&self, glyphs: &[&Glyph]) -> BTreeMap<usize, Vec<f64>> {
        let mut by_cell: BTreeMap<(usize, usize), Vec<&Glyph>> = BTreeMap::new();
        for g in glyphs {
            if let Some((r, c)) = self.cell(g.middle()) {
                by_cell.entry((c, r)).or_default().push(g);
            }
        }
        let mut columns: BTreeMap<usize, Option<Vec<Line>>> = BTreeMap::new();
        // top to bottom in each column
        for ((c, _), cell) in by_cell.into_iter().rev() {
            let column = columns.entry(c).or_insert_with(|| Some(Vec::new()));
            let mut lines = layout::lines(cell);
            match column {
                Some(l) if lines.len() < 2 => l.append(&mut lines),
                _ => *column = None,
            }
        }
        columns
            .into_iter()
            .filter_map(|(c, lines)| Some((c, column_cuts(&lines?)?)))
            .collect()
    }

    /// For each ruled row that holds several records, the positions that cut it into its lines of
    /// text; `xs` are the table's column edges.
    fn hidden_rows(&self, glyphs: &[&Glyph], xs: &[f64]) -> BTreeMap<usize, Vec<f64>> {
        let few = self.rows.at.len() <= 4;
        let mut by_row: BTreeMap<usize, Vec<&Glyph>> = BTreeMap::new();
        for g in glyphs {
            if let Some((r, _)) = self.cell(g.middle()) {
                by_row.entry(r).or_default().push(g);
            }
        }
        by_row
            .into_iter()
            .filter_map(|(r, row)| Some((r, row_cuts(row, xs, few)?)))
            .collect()
    }
}

/// The middles of the gaps between the column bands that the lines of a ruled column line up in:
/// over at least two lines of several cells, which are at least half of them, all of them fitting
/// the bands but those of one cell above the first (a header over the columns).
fn column_cuts(lines: &[Line]) -> Option<Vec<f64>> {
    let several = |l: &&Line| l.cells.len() > 1;
    let start = lines.iter().position(|l| l.cells.len() > 1)?;
    let body = lines.get(start..)?;
    let count = body.iter().filter(several).count();
    if count < 2 || count * 2 < body.len() {
        return None;
    }
    let mut bands: Vec<(f64, f64)> = body.first()?.cells.iter().map(|c| (c.x0, c.x1)).collect();
    if !body.iter().skip(1).all(|l| extend(&mut bands, l)) {
        return None;
    }
    let cuts = bands.windows(2).filter_map(|w| match w {
        [a, b] => Some((a.1 + b.0) / 2.0),
        _ => None,
    });
    Some(cuts.collect())
}

/// The positions between the lines of text of a ruled row, ascending, when they are records: the
/// row's first column with text has text beside each number of a column that holds only numbers,
/// one per line, at least three, on the first line or on half of the lines; or, in a grid of `few`
/// rows, each column with text has it on the same two lines, one of them numbers.
fn row_cuts(row: Vec<&Glyph>, xs: &[f64], few: bool) -> Option<Vec<f64>> {
    let lines = layout::baselines(row);
    // for each column, its lines of text and whether each is a number
    let mut columns: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
    let mut middles: Vec<f64> = Vec::with_capacity(lines.len());
    for line in lines {
        let mut texts: BTreeMap<usize, (bool, bool)> = BTreeMap::new();
        let mut size = 0.0f64;
        let y = line.first()?.y;
        for g in line {
            let mut chars = g.text.chars().filter(|c| !c.is_whitespace()).peekable();
            if chars.peek().is_none() {
                continue;
            }
            let Some(c) = band(xs, g.middle().0) else { continue };
            let t = texts.entry(c).or_insert((false, false));
            for ch in chars {
                t.0 |= ch.is_alphabetic();
                t.1 |= ch.is_numeric();
            }
            size = size.max(g.size);
        }
        if texts.is_empty() {
            continue;
        }
        for (c, (letter, digit)) in texts {
            columns
                .entry(c)
                .or_default()
                .push((middles.len(), digit && !letter));
        }
        middles.push(Glyph::middle_height(y, size));
    }
    let mut columns = columns.into_values();
    let first: Vec<usize> = columns.next()?.into_iter().map(|(l, _)| l).collect();
    let others: Vec<Vec<(usize, bool)>> = columns.collect();
    let pair = few && middles.len() == 2 && first.len() == 2 && others.iter().all(|c| c.len() == 2);
    let records = others.iter().any(|c| {
        let starts = c.first().is_some_and(|(l, _)| *l == 0) || c.len() * 2 >= middles.len();
        (pair || (c.len() >= 3 && starts))
            && c.iter()
                .all(|(l, number)| *number && first.binary_search(l).is_ok())
    });
    records.then(|| {
        let cuts = middles.windows(2).rev();
        cuts.filter_map(|w| match w {
            [a, b] => Some((a + b) / 2.0),
            _ => None,
        })
        .collect()
    })
}

/// A grid with the rows and columns its lines leave out: rows from the bottom, columns from the
/// left.
struct Sheet<'g> {
    grid: &'g Grid,
    rows: Vec<Part>,
    cols: Vec<Part>,
    ys: Vec<f64>,
    xs: Vec<f64>,
}

/// What separates two neighbouring cells.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    /// A line.
    Drawn,
    /// Nothing, where a main edge passes: the cells are merged.
    Merged,
    /// Nothing, on a short edge or one the lines leave out.
    Open,
}

impl Sheet<'_> {
    /// The side between a row and the one above it, in a column.
    fn above(&self, row: usize, col: usize) -> Side {
        let (Some(a), Some(b), Some(c)) = (self.rows.get(row), self.rows.get(row + 1), self.cols.get(col))
        else {
            return Side::Drawn;
        };
        side(&self.grid.rows, a.ruled, b.ruled, c.ruled)
    }

    /// The side between a column and the next, in a row.
    fn right(&self, row: usize, col: usize) -> Side {
        let (Some(a), Some(b), Some(r)) = (self.cols.get(col), self.cols.get(col + 1), self.rows.get(row))
        else {
            return Side::Drawn;
        };
        side(&self.grid.cols, a.ruled, b.ruled, r.ruled)
    }

    /// The cells' texts, row by row from the bottom.
    fn texts(&self, glyphs: &[&Glyph], turned: &[&Turned], enforce: bool) -> Vec<Option<String>> {
        let width = self.cols.len();
        let count = self.rows.len() * width;
        // `merged`: the cells that are one; `open`: those whose text may run across, side by side
        let mut merged = Groups::new(count);
        let mut open = Groups::new(count);
        for i in 0..count {
            let (r, c) = (i / width, i % width);
            let (up, right) = (self.above(r, c), self.right(r, c));
            if up == Side::Merged || (enforce && up == Side::Open) {
                merged.join(i, i + width);
                open.join(i, i + width);
            }
            if right == Side::Merged || (enforce && right == Side::Open) {
                merged.join(i, i + 1);
            }
            if right != Side::Drawn {
                open.join(i, i + 1);
            }
        }
        let cells: Vec<usize> = (0..count).map(|i| merged.root(i)).collect();
        // the first cell, top then left, of each merged one
        let mut firsts: BTreeMap<usize, usize> = BTreeMap::new();
        for r in (0..self.rows.len()).rev() {
            for (i, root) in cells.iter().enumerate().skip(r * width).take(width) {
                firsts.entry(*root).or_insert(i);
            }
        }
        let first_of = |cell: usize| cells.get(cell).and_then(|r| firsts.get(r)).copied();
        let mut out: Vec<Option<String>> = vec![None; count];
        let mut put = |cell: usize, text: &str| {
            if let Some(slot) = out.get_mut(cell) {
                match slot {
                    Some(t) => {
                        t.push(' ');
                        t.push_str(text);
                    }
                    None => *slot = Some(text.to_string()),
                }
            }
        };
        let at = |x: f64, y: f64| Some(band(&self.ys, y)? * width + band(&self.xs, x)?);
        let mut groups: BTreeMap<usize, Vec<&Glyph>> = BTreeMap::new();
        for g in glyphs {
            let (x, y) = g.middle();
            if let Some(cell) = at(x, y) {
                let key = if enforce {
                    first_of(cell).unwrap_or(cell)
                } else {
                    open.root(cell)
                };
                groups.entry(key).or_default().push(g);
            }
        }
        // the edges no line, or a short one, draws: texts on both sides may be close to each other
        let open_edges: Vec<f64> = self
            .cols
            .windows(2)
            .filter_map(|w| match w {
                [a, b] if a.ruled == b.ruled || !self.grid.cols.main(b.ruled) => Some(b.lo),
                _ => None,
            })
            .collect();
        for (key, held) in groups {
            if enforce {
                for line in layout::lines(held) {
                    line.in_order().for_each(|c| put(key, &c.text));
                }
                continue;
            }
            let lines = layout::cut_lines(held, &open_edges);
            let one_row = self.lines_of_one_row(&lines);
            for line in &lines {
                let y = Glyph::middle_height(line.y, line.size);
                for run in line.in_order() {
                    let Some(cell) = at(run.first, y) else { continue };
                    let cell = self.cell_of(cell, line.cells.len() == 1, &cells);
                    // the top of a cell merged over rows
                    let cell = match one_row {
                        true => self.top_of(cell, &cells),
                        false => cell,
                    };
                    put(cell, &run.text);
                }
            }
        }
        let mut sideways: BTreeMap<usize, Vec<&Turned>> = BTreeMap::new();
        for t in turned {
            if let Some(cell) = at(t.middle.0, t.middle.1).and_then(first_of) {
                sideways.entry(cell).or_default().push(t);
            }
        }
        for (cell, held) in sideways {
            for line in turned_lines(held.into_iter()) {
                put(cell, &line);
            }
        }
        out
    }

    /// The cell for a run of words whose first glyph is in `cell`: that one, or, when the run is the
    /// only one of its line, the first of the cells merged with it in its row.
    fn cell_of(&self, cell: usize, alone: bool, merged: &[usize]) -> usize {
        let row = cell - cell % self.cols.len().max(1);
        let left = (row..=cell).rev();
        left.take_while(|i| alone && merged.get(*i) == merged.get(cell))
            .last()
            .unwrap_or(cell)
    }

    /// The highest cell of `cell`'s column merged with it.
    fn top_of(&self, cell: usize, merged: &[usize]) -> usize {
        let width = self.cols.len().max(1);
        let up = (cell..merged.len()).step_by(width);
        up.take_while(|i| merged.get(*i) == merged.get(cell))
            .last()
            .unwrap_or(cell)
    }

    /// Whether lines of text read as those of one cell: one line, or lines closer to each other
    /// than the rows they are in.
    fn lines_of_one_row(&self, lines: &[Line]) -> bool {
        lines.windows(2).all(|w| {
            let [a, b] = w else { return true };
            let height = [a, b]
                .iter()
                .filter_map(|l| self.rows.get(band(&self.ys, Glyph::middle_height(l.y, l.size))?))
                .map(|p| p.hi - p.lo)
                .fold(f64::INFINITY, f64::min);
            a.y - b.y < ROW_PITCH * height
        })
    }
}

/// The side between two neighbouring parts, in the ruled parts `a` and `b`, along the ruled part
/// `along` of the other axis.
fn side(edges: &Edges, a: usize, b: usize, along: usize) -> Side {
    match b {
        b if a == b => Side::Open,
        b if edges.drawn(b, along) => Side::Drawn,
        b if edges.main(b) => Side::Merged,
        _ => Side::Open,
    }
}

/// Groups of things that are joined two by two.
struct Groups(Vec<usize>);

impl Groups {
    fn new(n: usize) -> Groups {
        Groups((0..n).collect())
    }

    /// The root of `i`'s group, halving the path on the way.
    fn root(&mut self, mut i: usize) -> usize {
        while let Some(&p) = self.0.get(i) {
            if p == i {
                break;
            }
            let up = self.0.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.0.get_mut(i) {
                *slot = up;
            }
            i = up;
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        if let Some(p) = self.0.get_mut(a.max(b)) {
            *p = a.min(b);
        }
    }
}
