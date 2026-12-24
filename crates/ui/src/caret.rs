//! The caret, the selection and the mouse in a text box with Hebrew or Arabic in it: where a place
//! of the text is drawn, which place is under the pointer, and where the arrows go, on the layout
//! [`crate::bidi::editable`] makes. Places are counted in the order the text is read; the arrows
//! follow the order it is drawn in.
//!
//! Role: navigate text (egui)

use std::ops::Range;

use egui::epaint::text::cursor::LayoutCursor;
use egui::epaint::text::{Glyph, Row};
use egui::text::CCursor;
use egui::{Galley, Pos2, Rect, Vec2, pos2};

/// A place between two characters. Where the direction changes the place is drawn at two spots:
/// beside the character before it or beside the one after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) row: usize,
    /// The characters of the row before it.
    pub(crate) column: usize,
    /// Drawn beside the character after it, or at the end of the row, instead of beside the one
    /// before it.
    pub(crate) before_next: bool,
}

/// A character with its marks, as it is drawn.
#[derive(Clone, Debug)]
struct Cell {
    /// Its characters in the row.
    columns: Range<usize>,
    left: f32,
    right: f32,
    right_to_left: bool,
    /// Whether it belongs to a word.
    word: bool,
}

impl Cell {
    /// The place at its left or its right side.
    fn side(&self, row: usize, right: bool) -> Place {
        let before = right == self.right_to_left;
        Place {
            row,
            column: if before {
                self.columns.start
            } else {
                self.columns.end
            },
            before_next: before,
        }
    }
}

fn sides(g: &Glyph) -> (f32, f32) {
    let end = g.pos.x + g.advance_width;
    (g.pos.x.min(end), g.pos.x.max(end))
}

/// The characters of `row` from left to right.
fn cells(row: &Row) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    for (i, g) in row.glyphs.iter().enumerate() {
        let (left, right) = sides(g);
        match out.last_mut() {
            Some(c) if left >= right => c.columns.end = i + 1,
            _ => out.push(Cell {
                columns: i..i + 1,
                left,
                right,
                right_to_left: g.advance_width.is_sign_negative(),
                word: g.chr.is_alphanumeric() || g.chr == '_',
            }),
        }
    }
    out.sort_by(|a, b| a.left.total_cmp(&b.left));
    out
}

/// Whether the paragraph of `row` is read from right to left: its end is then at its left.
fn from_right(row: &Row) -> bool {
    !row.glyphs.is_empty() && row.size.x <= 0.0
}

/// The place of cursor `c`, drawn beside the character before it.
pub(crate) fn place(galley: &Galley, c: CCursor) -> Place {
    let at = galley.layout_from_cursor(c);
    let len = galley.rows.get(at.row).map_or(0, |r| r.glyphs.len());
    Place {
        row: at.row,
        column: at.column.0.min(len),
        before_next: false,
    }
}

/// The cursor at `place`.
pub(crate) fn cursor(galley: &Galley, place: Place) -> CCursor {
    let before = galley.rows.iter().take(place.row);
    let start: usize = before.map(|r| r.char_count_including_newline().0).sum();
    let len = galley.rows.get(place.row).map_or(0, |r| r.glyphs.len());
    CCursor {
        prefer_next_row: place.column < len,
        ..CCursor::new(start + place.column)
    }
}

/// Where `place` is drawn in the galley: a rectangle without width, as high as its row.
pub(crate) fn rect(galley: &Galley, place: Place) -> Rect {
    let Some(row) = galley.rows.get(place.row) else {
        return galley.pos_from_cursor(galley.end());
    };
    let previous = place.column.checked_sub(1).and_then(|i| row.glyphs.get(i));
    match previous {
        Some(g) if !place.before_next => {
            let x = row.pos.x + g.pos.x + g.advance_width;
            Rect::from_min_max(pos2(x, row.min_y()), pos2(x, row.max_y()))
        }
        _ => galley.pos_from_layout_cursor(&LayoutCursor {
            row: place.row,
            column: egui::epaint::text::CharIndex(place.column),
        }),
    }
}

/// The place nearest to `at`, a point of the galley, and the character of the text it is on (the
/// last one of a row past its end).
pub(crate) fn hit(galley: &Galley, at: Vec2) -> (Place, usize) {
    let mut start = 0;
    let mut nearest: Option<(f32, usize, usize)> = None;
    for (i, row) in galley.rows.iter().enumerate() {
        let far = (row.min_y() - at.y).max(at.y - row.max_y()).max(0.0);
        if nearest.is_none_or(|n| far < n.0) {
            nearest = Some((far, i, start));
        }
        start += row.char_count_including_newline().0;
    }
    let first = Place {
        row: 0,
        column: 0,
        before_next: true,
    };
    let Some((far, i, start)) = nearest else {
        return (first, 0);
    };
    let Some(row) = galley.rows.get(i) else {
        return (first, 0);
    };
    let place = |column| Place {
        row: i,
        column,
        before_next: true,
    };
    let len = row.glyphs.len();
    // egui's margin above and below a text, where a drag selects to its start or its end
    if far > 5.0 {
        let above = at.y < row.min_y();
        let column = if above { 0 } else { len };
        return (place(column), start + column);
    }
    let x = at.x - row.pos.x;
    let cells = cells(row);
    let (Some(l), Some(r)) = (cells.first(), cells.last()) else {
        return (place(0), start);
    };
    let last = start + len.saturating_sub(1);
    if x < l.left || x > r.right {
        return if (x < l.left) == from_right(row) {
            (place(len), last)
        } else {
            (place(0), start)
        };
    }
    let on = cells.iter().find(|c| x <= c.right).unwrap_or(r);
    let right = x > (on.left + on.right) / 2.0;
    (on.side(i, right), start + on.columns.start)
}

/// The cursor nearest to `at`, a point of the galley of any text box.
pub(crate) fn cursor_at(galley: &Galley, at: Vec2) -> CCursor {
    if is_editable(galley) {
        cursor(galley, hit(galley, at).0)
    } else {
        galley.cursor_from_pos(at)
    }
}

/// Whether [`crate::bidi::editable`] made `galley`: it alone has characters written from right to
/// left at their right edge.
fn is_editable(galley: &Galley) -> bool {
    let mut glyphs = galley.rows.iter().flat_map(|r| r.glyphs.iter());
    glyphs.any(|g| g.advance_width.is_sign_negative())
}

/// How far an arrow goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    Character,
    Word,
}

/// The place one character or one word to the left or the right of `from`, as the text is drawn. At
/// the side of a row it goes on with the row before or after it.
pub(crate) fn beside(galley: &Galley, from: Place, right: bool, by: By) -> Place {
    let mut at = from;
    let mut in_word = false;
    // each turn crosses a character or a row's end
    let turns = galley.rows.iter().map(|r| r.glyphs.len() + 2).sum::<usize>();
    let mut row_cells: Option<(usize, Vec<Cell>)> = None;
    for _ in 0..turns {
        let Some(row) = galley.rows.get(at.row) else {
            return at;
        };
        let cells = match row_cells.take() {
            Some((i, c)) if i == at.row => c,
            _ => cells(row),
        };
        let gap = gap(row, &cells, at);
        let next = if right {
            cells.get(gap)
        } else {
            gap.checked_sub(1).and_then(|g| cells.get(g))
        };
        let Some(cell) = next else {
            if in_word {
                return at;
            }
            let forward = right != from_right(row);
            let Some(crossed) = other_row(galley, at.row, forward) else {
                return at;
            };
            let first = at.row.min(crossed.row);
            at = crossed;
            // a line break is a character; the end of a row that wraps is the start of the next one
            let line_break = galley.rows.get(first).is_some_and(|r| r.ends_with_newline);
            if by == By::Character && line_break {
                return at;
            }
            continue;
        };
        if in_word && !cell.word {
            return at;
        }
        at = cell.side(at.row, right);
        in_word |= cell.word;
        if by == By::Character {
            return at;
        }
        row_cells = Some((at.row, cells));
    }
    at
}

/// The number of `cells` at the left of place `at`.
fn gap(row: &Row, cells: &[Cell], at: Place) -> usize {
    let on = |column: usize| cells.iter().position(|c| c.columns.contains(&column));
    let (found, after) = if at.before_next || at.column == 0 {
        (on(at.column), false)
    } else {
        (at.column.checked_sub(1).and_then(on), true)
    };
    match found.and_then(|i| cells.get(i).map(|c| (i, c))) {
        Some((i, c)) => i + usize::from(after != c.right_to_left),
        None if from_right(row) => 0,
        None => cells.len(),
    }
}

/// The start of the row after `row`, or the end of the one before it.
fn other_row(galley: &Galley, row: usize, forward: bool) -> Option<Place> {
    let to = if forward { row + 1 } else { row.checked_sub(1)? };
    let len = galley.rows.get(to)?.glyphs.len();
    Some(Place {
        row: to,
        column: if forward { 0 } else { len },
        before_next: true,
    })
}

/// The place above or below `from` at `x` of the galley; the start or the end of the text past its
/// first or its last row.
pub(crate) fn vertical(galley: &Galley, from: Place, x: f32, down: bool) -> Place {
    let to = if down {
        Some(from.row + 1)
    } else {
        from.row.checked_sub(1)
    };
    match to.and_then(|r| galley.rows.get(r)) {
        Some(row) => hit(galley, pos2(x, row.rect().center().y).to_vec2()).0,
        None => edge(galley, down),
    }
}

/// The start or the end of the text.
pub(crate) fn edge(galley: &Galley, end: bool) -> Place {
    let row = if end {
        galley.rows.len().saturating_sub(1)
    } else {
        0
    };
    row_edge(galley, row, end)
}

/// The start or the end of row `row`.
pub(crate) fn row_edge(galley: &Galley, row: usize, end: bool) -> Place {
    let len = galley.rows.get(row).map_or(0, |r| r.glyphs.len());
    Place {
        row,
        column: if end { len } else { 0 },
        before_next: true,
    }
}

/// The left or the right side of row `row`.
pub(crate) fn row_side(galley: &Galley, row: usize, right: bool) -> Place {
    let rtl = galley.rows.get(row).is_some_and(|r| from_right(r));
    row_edge(galley, row, right != rtl)
}

/// Whether `a` is drawn at the left of `b`, or on a row whose text comes before it there.
pub(crate) fn is_left_of(galley: &Galley, a: Place, b: Place) -> bool {
    if a.row == b.row {
        return rect(galley, a).min.x < rect(galley, b).min.x;
    }
    let rtl = galley.rows.get(a.row).is_some_and(|r| from_right(r));
    (a.row < b.row) != rtl
}

/// Where characters `chars` are drawn in the galley of any text box: the row and its left and
/// right, in the row. With `breaks`, a line break among them has some room at its row's end.
pub(crate) fn spans(galley: &Galley, chars: Range<usize>, breaks: bool) -> Vec<(usize, Range<f32>)> {
    let mut out: Vec<(usize, Range<f32>)> = Vec::new();
    let mut start = 0;
    for (i, row) in galley.rows.iter().enumerate() {
        let len = row.glyphs.len();
        let all = row.char_count_including_newline().0;
        if start + all <= chars.start {
            start += all;
            continue;
        }
        let here = |c: usize| chars.contains(&(start + c));
        for c in cells(row) {
            if !c.columns.clone().any(here) {
                continue;
            }
            match out.last_mut() {
                Some((r, x)) if *r == i && (x.end - c.left).abs() < 0.5 => x.end = c.right,
                _ => out.push((i, c.left..c.right)),
            }
        }
        // the line break
        if breaks && row.ends_with_newline && here(len) {
            let x = rect(galley, row_edge(galley, i, true)).min.x - row.pos.x;
            let wide = row.height() * 0.5;
            out.push((i, if from_right(row) { x - wide..x } else { x..x + wide }));
        }
        start += all;
        if start >= chars.end {
            break;
        }
    }
    out
}

/// The word around character `index` of `text`: the letters and digits, the spaces or the other
/// characters beside it that are of its kind, in its line.
pub(crate) fn word_at(text: &str, index: usize) -> Range<usize> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Space,
        Other,
        Break,
    }
    let kind = |c: char| match c {
        '\n' => Kind::Break,
        c if c.is_alphanumeric() || c == '_' => Kind::Word,
        c if c.is_whitespace() => Kind::Space,
        _ => Kind::Other,
    };
    // the run of one kind that holds the character; a mark is of the kind of what it follows
    let mut run = 0..0;
    let mut last: Option<Kind> = None;
    for (i, c) in text.chars().enumerate() {
        let of = if bicraft_render::bidi::follows(c) && last.as_ref().is_some_and(|k| *k != Kind::Break) {
            None
        } else {
            Some(kind(c))
        };
        if of.is_some() && of != last {
            if i > index {
                return run;
            }
            run.start = i;
            last = of;
        }
        run.end = i + 1;
        if last == Some(Kind::Break) {
            if i >= index {
                return i..i;
            }
            last = None;
            run = i + 1..i + 1;
        }
    }
    run
}

/// The line around character `index` of `text`, without its line break.
pub(crate) fn line_at(text: &str, index: usize) -> Range<usize> {
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.chars().count();
        if index <= end {
            return start..end;
        }
        start = end + 1;
    }
    start.saturating_sub(1)..start.saturating_sub(1)
}

/// `at`, a point of the window, as one of a galley drawn at `origin`.
pub(crate) fn in_galley(at: Pos2, origin: Pos2, galley: &Galley) -> Vec2 {
    at - origin + egui::vec2(galley.rect.left(), 0.0)
}
