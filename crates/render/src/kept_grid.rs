//! The formatted rows of a table or a matrix, kept from one drawing of a page to the next: the wheel over a long table
//! draws it again at each frame, from another row, and its cells and its columns' widths are those of the
//! frame before. They are found again by what they come from, never by where it is in memory.
//!
//! Role: cache table matrix row

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};

use crate::tables::{Cell, Head, Layout};

/// The rows from which a table is kept: a shorter one is formatted sooner than it is looked up.
pub(crate) const KEPT_FROM: usize = 50;
/// Most cells kept in all.
const MAX_CELLS: usize = 40_000;
/// Most tables kept.
const MAX_GRIDS: usize = 16;

/// A row for a copy of cells ([`crate::hits::GridRows::rows`]).
pub(crate) type CopyRow = Vec<(usize, String, Option<String>)>;

/// A table's formatted rows, and what its drawing finds from all of them.
#[derive(Debug, Default)]
pub struct Kept {
    pub(crate) body: Vec<Vec<Cell>>,
    /// A matrix's headers, its total row, its rows of column groups, and its points and menus.
    pub(crate) heads: Vec<Head>,
    pub(crate) total: Option<Vec<Cell>>,
    pub(crate) tops: Vec<Vec<(String, usize, bool)>>,
    pub(crate) lay: Layout,
    /// Each column's natural width.
    pub(crate) widths: OnceLock<Vec<f32>>,
    pub(crate) copy: OnceLock<Arc<Vec<CopyRow>>>,
}

impl Kept {
    pub(crate) fn new(body: Vec<Vec<Cell>>) -> Kept {
        Kept {
            body,
            ..Kept::default()
        }
    }

    /// Its cells, those of a matrix twice: each has its point.
    fn cells(&self) -> usize {
        let cells: usize = self.body.iter().map(Vec::len).sum();
        cells.saturating_add(self.lay.cell_hits.iter().map(Vec::len).sum())
    }
}

/// The tables drawn last, the one drawn just now at the end.
#[derive(Default)]
pub(crate) struct Grids(Vec<(u64, Arc<Kept>)>);

impl Grids {
    pub fn get(&mut self, key: u64) -> Option<Arc<Kept>> {
        let at = self.0.iter().position(|(k, _)| *k == key)?;
        let found = self.0.remove(at);
        let kept = Arc::clone(&found.1);
        self.0.push(found);
        Some(kept)
    }

    /// Keeps `grid`, and no longer those drawn longest ago, past what may be kept. One with pictures is not:
    /// they would stay in memory with it.
    pub fn keep(&mut self, key: u64, grid: &Arc<Kept>) {
        let pictures = grid.body.iter().flatten().any(|c| c.img.is_some());
        if pictures || grid.cells() > MAX_CELLS {
            return;
        }
        self.0.push((key, Arc::clone(grid)));
        while self.0.len() > MAX_GRIDS || self.0.iter().map(|(_, g)| g.cells()).sum::<usize>() > MAX_CELLS {
            self.0.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The mark of a table's data and of what else its texts and widths come from.
pub(crate) fn key(data: u64, rest: &impl std::fmt::Debug) -> u64 {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    format!("{rest:?}").hash(&mut h);
    h.finish()
}

/// The mark of the data `d` of a table visual.
pub(crate) fn of_data(d: &serde_json::Value) -> u64 {
    let mut h = DefaultHasher::new();
    d.hash(&mut h);
    h.finish()
}
