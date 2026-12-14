//! A page's glyphs as a grid of text: rows by baseline, top to bottom; in each row, words by
//! small gaps and cells by gaps of at least one font size; columns from the horizontal bands
//! the cells of rows with several cells cover. These rules are BIcraft's own, not Power Query's.
//!
//! Role: group text layout

use super::text::Glyph;

/// A gap wider than this many font sizes separates words.
const WORD_GAP: f64 = 0.15;
/// A gap at least this many font sizes wide separates cells.
const CELL_GAP: f64 = 1.0;
/// Baselines closer than this many font sizes are one row.
const ROW_TOLERANCE: f64 = 0.35;

/// A run of words between cell gaps.
pub(crate) struct Cell {
    pub(crate) x0: f64,
    pub(crate) x1: f64,
    pub(crate) text: String,
}

/// A row of text: its baseline, its largest font size and its cells, left to right.
pub(crate) struct Line {
    pub(crate) y: f64,
    pub(crate) size: f64,
    pub(crate) cells: Vec<Cell>,
}

/// The page's text as rows of cells, every row as wide as the widest (`None`: no text there).
pub(crate) fn grid(glyphs: &[Glyph]) -> Vec<Vec<Option<String>>> {
    let rows = lines(glyphs.iter().collect());
    let bands = bands(&rows);
    place(rows, &bands)
}

/// The glyphs as rows by baseline, top to bottom, each row's cells left to right.
pub(crate) fn lines(mut order: Vec<&Glyph>) -> Vec<Line> {
    order.sort_by(|a, b| b.y.total_cmp(&a.y).then(a.x0.total_cmp(&b.x0)));
    let mut lines: Vec<Vec<&Glyph>> = Vec::new();
    let mut base: Option<(f64, f64)> = None;
    for g in order {
        match (base, lines.last_mut()) {
            (Some((y, size)), Some(line)) if (y - g.y).abs() <= ROW_TOLERANCE * size.max(g.size) => {
                line.push(g)
            }
            _ => {
                base = Some((g.y, g.size));
                lines.push(vec![g]);
            }
        }
    }
    lines
        .into_iter()
        .filter_map(|mut line| {
            let y = line.first()?.y;
            let size = line.iter().map(|g| g.size).fold(0.0, f64::max);
            line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
            let cells = cells(&line);
            (!cells.is_empty()).then_some(Line { y, size, cells })
        })
        .collect()
}

/// The horizontal bands the cells of rows with several cells cover, left to right
/// (overlapping cells merge bands): a title or a paragraph line spans them all.
pub(crate) fn bands(rows: &[Line]) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = rows
        .iter()
        .filter(|r| r.cells.len() > 1)
        .flat_map(|r| r.cells.iter().map(|c| (c.x0, c.x1)))
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bands: Vec<(f64, f64)> = Vec::new();
    for (x0, x1) in spans {
        match bands.last_mut() {
            Some(b) if x0 <= b.1 => b.1 = b.1.max(x1),
            _ => bands.push((x0, x1)),
        }
    }
    bands
}

/// The rows' cells in the columns `bands` (one column when there is none): a cell goes to the
/// first band it overlaps, else the last band that starts before it; two cells in one band are
/// joined by a space.
pub(crate) fn place(rows: Vec<Line>, bands: &[(f64, f64)]) -> Vec<Vec<Option<String>>> {
    let width = bands.len().max(1);
    rows.into_iter()
        .map(|r| {
            let mut out: Vec<Option<String>> = vec![None; width];
            for c in r.cells {
                let i = bands
                    .iter()
                    .position(|b| c.x0 <= b.1 && c.x1 >= b.0)
                    .or_else(|| bands.iter().rposition(|b| b.0 <= c.x0))
                    .unwrap_or(0);
                if let Some(slot) = out.get_mut(i) {
                    match slot {
                        Some(t) => {
                            t.push(' ');
                            t.push_str(&c.text);
                        }
                        None => *slot = Some(c.text),
                    }
                }
            }
            out
        })
        .collect()
}

/// One row's glyphs, left to right, as cells; white space separates words and is not kept, a
/// glyph drawn again over itself (a bold effect) is read once.
fn cells(line: &[&Glyph]) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    let mut prev: Option<&Glyph> = None;
    let mut space_before = false;
    for &g in line {
        if g.text.chars().all(char::is_whitespace) {
            space_before = true;
            continue;
        }
        let size = g.size.max(prev.map_or(0.0, |p| p.size)).max(f64::MIN_POSITIVE);
        if let Some(p) = prev
            && p.text == g.text
            && (g.x0 - p.x0).abs() < 0.2 * size
        {
            continue;
        }
        let gap = prev.map_or(f64::INFINITY, |p| g.x0 - p.x1);
        match out.last_mut() {
            Some(cell) if gap < CELL_GAP * size => {
                if space_before || gap > WORD_GAP * size {
                    cell.text.push(' ');
                }
                cell.text.push_str(&g.text);
                cell.x1 = cell.x1.max(g.x1);
            }
            _ => out.push(Cell {
                x0: g.x0,
                x1: g.x1,
                text: g.text.clone(),
            }),
        }
        prev = Some(g);
        space_before = false;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(x: f64, y: f64, s: &str) -> Vec<Glyph> {
        s.chars()
            .enumerate()
            .map(|(i, c)| Glyph {
                x0: x + 5.0 * i as f64,
                x1: x + 5.0 * (i + 1) as f64,
                y,
                size: 10.0,
                text: c.to_string(),
            })
            .collect()
    }

    #[test]
    fn rows_by_baseline_and_columns_by_gaps() {
        let mut g = Vec::new();
        g.extend(word(72.0, 760.0, "Fruit list of the season"));
        g.extend(word(72.0, 700.0, "Name"));
        g.extend(word(200.0, 700.0, "Amount"));
        // a baseline a little lower is the same row
        g.extend(word(200.0, 685.5, "12"));
        g.extend(word(72.0, 686.0, "Apple"));
        g.extend(word(72.0, 672.0, "Pear"));
        g.extend(word(97.0 + 1.0, 672.0, "tree"));
        g.extend(word(72.0, 658.0, "Plum"));
        let t = grid(&g);
        let s = |v: &str| Some(v.to_string());
        assert_eq!(
            t,
            vec![
                vec![s("Fruit list of the season"), None],
                vec![s("Name"), s("Amount")],
                vec![s("Apple"), s("12")],
                vec![s("Pear tree"), None],
                vec![s("Plum"), None],
            ]
        );
    }

    #[test]
    fn a_page_without_several_cells_is_one_column() {
        let mut g = word(72.0, 700.0, "One line");
        g.extend(word(72.0, 680.0, "Another"));
        assert_eq!(grid(&g).iter().map(Vec::len).max(), Some(1));
        assert!(grid(&[]).is_empty());
    }
}
