//! Group members' positions: page positions in memory, relative to the parent group in the files.
//! Role: convert layout visual (desktop-compatible)
//!
//! Power BI Desktop saves a visual group's `x` and `y` relative to its own parent group (the page
//! for a top-level group) and each member's relative to the group named by its `parentGroupName`,
//! in PBIR `visual.json` and in the legacy layout's visual containers alike
//! (docs/formats/pbir.md, "Visual groups"). [`Page`] keeps page positions, so the engine, the
//! renderer and the canvas never add offsets: a reader calls [`positions_to_page`] once a page's
//! visuals are read, and a writer saves [`file_xy`]. A parent that is missing or a chain of groups
//! that loops leaves the visual at its own numbers, on reading and on writing alike.

use crate::{Page, Visual};

/// The numbers a reader changed where a writer could not give them back exactly by subtraction
/// (floating-point sums are not always invertible), so a visual that did not move is saved as it
/// was read. Not part of the report: it compares equal to any other and is never serialized.
#[derive(Debug, Clone, Default)]
pub struct ReadPositions(Vec<ReadPosition>);

impl PartialEq for ReadPositions {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// An `x`, `y` pair.
type Xy = (f64, f64);

#[derive(Debug, Clone)]
struct ReadPosition {
    name: String,
    /// The `x`, `y` in the file.
    file: Xy,
    /// The page position the reader gave the visual.
    page: Xy,
    /// The parent group's page position when it was read.
    origin: Xy,
}

/// The visual named `name` on `page`: exact name first, then ignoring ASCII case (the engine
/// matches group names that way).
fn find(page: &Page, name: &str) -> Option<usize> {
    page.visuals.iter().position(|v| v.name == name).or_else(|| {
        page.visuals
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name))
    })
}

/// Groups nested deeper than this are taken as broken: hostile files cannot make the walk long.
const MAX_DEPTH: usize = 64;

/// The visual's groups, innermost first, as indices into `page.visuals`; `None` when a group
/// named on the way is missing, the chain loops or it is deeper than [`MAX_DEPTH`] (the visual
/// then keeps its own numbers).
fn chain(page: &Page, v: &Visual) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    let mut parent = v.parent_group.as_deref();
    while let Some(name) = parent {
        let i = find(page, name)?;
        if out.len() >= MAX_DEPTH || out.contains(&i) {
            return None;
        }
        let g = page.visuals.get(i)?;
        if std::ptr::eq(g, v) {
            return None;
        }
        out.push(i);
        parent = g.parent_group.as_deref();
    }
    Some(out)
}

/// Turns the positions of `page`'s visuals, as read from a file (each relative to its parent
/// group), into page positions. Call once per page, right after reading its visuals.
pub fn positions_to_page(page: &mut Page) {
    let file: Vec<Xy> = page
        .visuals
        .iter()
        .map(|v| (v.position.x, v.position.y))
        .collect();
    // (visual index, its parent group's page position)
    let mut updates: Vec<(usize, Xy)> = Vec::new();
    for (i, v) in page.visuals.iter().enumerate() {
        let Some(groups) = chain(page, v) else {
            continue;
        };
        if groups.is_empty() {
            continue;
        }
        // From the outermost group in, as the writer reads the parent's page position.
        let mut origin = (0.0, 0.0);
        for g in groups.iter().rev() {
            if let Some(&(x, y)) = file.get(*g) {
                origin = (x + origin.0, y + origin.1);
            }
        }
        updates.push((i, origin));
    }
    let mut hints = Vec::new();
    for (i, origin) in updates {
        let Some(v) = page.visuals.get_mut(i) else {
            continue;
        };
        let (fx, fy) = (v.position.x, v.position.y);
        let px = fx + origin.0;
        let py = fy + origin.1;
        v.position.x = px;
        v.position.y = py;
        if px - origin.0 != fx || py - origin.1 != fy {
            hints.push(ReadPosition {
                name: v.name.clone(),
                file: (fx, fy),
                page: (px, py),
                origin,
            });
        }
    }
    page.read_positions = ReadPositions(hints);
}

/// The `x`, `y` a writer saves for `v`, a visual of `page`: its page position less its parent
/// group's, or the numbers read when neither it nor its group moved.
pub fn file_xy(page: &Page, v: &Visual) -> (f64, f64) {
    let (x, y) = (v.position.x, v.position.y);
    let Some(parent) = chain(page, v)
        .and_then(|c| c.first().copied())
        .and_then(|i| page.visuals.get(i))
    else {
        return (x, y);
    };
    let origin = (parent.position.x, parent.position.y);
    let read = page
        .read_positions
        .0
        .iter()
        .find(|h| h.name == v.name && h.page == (x, y) && h.origin == origin);
    match read {
        Some(h) => h.file,
        None => (x - origin.0, y - origin.1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;

    fn visual(name: &str, x: f64, y: f64, parent: Option<&str>) -> Visual {
        Visual {
            name: name.into(),
            position: Position {
                x,
                y,
                width: 10.0,
                height: 10.0,
                ..Default::default()
            },
            parent_group: parent.map(str::to_string),
            ..Default::default()
        }
    }

    fn xy(page: &Page, name: &str) -> (f64, f64) {
        page.visual(name).map(|v| (v.position.x, v.position.y)).unwrap()
    }

    #[test]
    fn nested_members_get_page_positions_and_save_relative_ones() {
        // Desktop's nested groups (layout-oracle/groups/desktop): outer at (100, 50), inner at
        // (20, 30) in it, a card at (10, 10) in the inner one.
        let mut page = Page {
            visuals: vec![
                visual("card", 10.0, 10.0, Some("inner")),
                visual("inner", 20.0, 30.0, Some("outer")),
                visual("outer", 100.0, 50.0, None),
                visual("chart", 340.0, 0.0, Some("OUTER")),
            ],
            ..Default::default()
        };
        let file: Vec<Xy> = page
            .visuals
            .iter()
            .map(|v| (v.position.x, v.position.y))
            .collect();
        positions_to_page(&mut page);
        assert_eq!(xy(&page, "outer"), (100.0, 50.0));
        assert_eq!(xy(&page, "inner"), (120.0, 80.0));
        assert_eq!(xy(&page, "card"), (130.0, 90.0));
        assert_eq!(xy(&page, "chart"), (440.0, 50.0));
        let saved: Vec<(f64, f64)> = page.visuals.iter().map(|v| file_xy(&page, v)).collect();
        assert_eq!(saved, file);
    }

    #[test]
    fn missing_parents_and_loops_keep_their_numbers() {
        let mut page = Page {
            visuals: vec![
                visual("a", 5.0, 5.0, Some("b")),
                visual("b", 7.0, 7.0, Some("a")),
                visual("c", 9.0, 9.0, Some("gone")),
                visual("d", 11.0, 11.0, Some("d")),
            ],
            ..Default::default()
        };
        let before = page.clone();
        positions_to_page(&mut page);
        assert_eq!(page, before);
        for v in &page.visuals {
            assert_eq!(file_xy(&page, v), (v.position.x, v.position.y));
        }
    }

    #[test]
    fn chains_deeper_than_the_cap_keep_their_numbers() {
        let n = MAX_DEPTH + 2;
        let mut page = Page::default();
        for i in 0..n {
            let parent = (i + 1 < n).then(|| format!("g{}", i + 1));
            page.visuals
                .push(visual(&format!("g{i}"), 1.0, 1.0, parent.as_deref()));
        }
        positions_to_page(&mut page);
        // The innermost is too deep; the one just under the cap gets every offset.
        assert_eq!(xy(&page, "g0"), (1.0, 1.0));
        assert_eq!(xy(&page, "g1"), (n as f64 - 1.0, n as f64 - 1.0));
        for v in &page.visuals {
            assert_eq!(file_xy(&page, v), (1.0, 1.0));
        }
    }

    #[test]
    fn unmoved_visuals_save_the_numbers_read_even_when_sums_round() {
        // 0.1 + 100 - 100 is not 0.1 in floating point.
        let mut page = Page {
            visuals: vec![visual("g", 100.0, 1e17, None), visual("m", 0.1, 3.0, Some("g"))],
            ..Default::default()
        };
        positions_to_page(&mut page);
        let m = page.visual("m").unwrap().clone();
        assert_eq!(file_xy(&page, &m), (0.1, 3.0));
        // Moved, it saves its new place relative to the group.
        let mut moved = m;
        moved.position.x = 150.0;
        assert_eq!(file_xy(&page, &moved).0, 50.0);
    }
}
