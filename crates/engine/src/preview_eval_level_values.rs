//! The values of every level of a matrix, made with those of its cells: the page asks for its cells, then for each level of subtotals as
//! for a visual of its own (`preview_matrix.rs`). The first of these questions, asked of the plan by blocks, is told which levels come
//! after it, and answers them all: what a finer level added up gives a coarser one without another reading
//! (`preview_eval_batch_finer.rs`). Each level finds its values here when it asks the very same.
//!
//! Role: cache measure cell (fast-path)

use std::sync::Arc;

use super::batch::callers::{InCells, Item};
use super::storage::cells::CellItem;
use super::storage::{RelKey, rel_key};
use super::{Agg, ColId, Combos, Engine, Env, FCtx, Fail, Field, Narrowed};

/// Most combinations of a level whose values are made before it asks for them.
const MOST_CELLS: usize = 1 << 20;

#[cfg(test)]
thread_local! {
    /// Levels that found their values made, on this thread.
    static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Each level is asked by itself, as where the levels cannot be made together.
    static ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether each level of this thread's visuals is asked by itself from here on.
#[cfg(test)]
pub(in crate::preview) fn set_levels_alone(on: bool) {
    ALONE.with(|a| a.set(on));
}

/// How many levels found their values made so far on this thread.
#[cfg(test)]
pub(in crate::preview) fn taken() -> usize {
    TAKEN.with(std::cell::Cell::get)
}

/// The levels that a visual's cells are to be answered with, and their values once made.
#[derive(Default)]
pub(in crate::preview) struct LevelValues {
    /// The grouping fields each level keeps, by their places in the visual.
    wanted: Vec<Vec<usize>>,
    made: Vec<Level>,
}

impl LevelValues {
    /// Those of a visual whose levels keep the fields `wanted`.
    pub(in crate::preview) fn of(wanted: Vec<Vec<usize>>) -> LevelValues {
        LevelValues {
            wanted,
            made: Vec::new(),
        }
    }
}

/// What a value is, without what the evaluator that asks holds of it.
#[derive(PartialEq, Eq)]
enum What {
    Measure(String),
    Agg(Agg, ColId),
}

/// What the values of cells are asked under.
#[derive(PartialEq, Eq)]
struct Asked {
    items: Vec<What>,
    groups: Vec<ColId>,
    codes: Arc<Vec<u32>>,
    cells: usize,
    filters: Vec<u64>,
    rels: RelKey,
    applied: super::calc::Spent,
}

struct Level {
    asked: Asked,
    values: InCells,
}

impl Engine<'_, '_> {
    fn values_asked(
        &mut self,
        items: &[Item],
        base: &FCtx,
        groups: &[ColId],
        cells: &Combos,
    ) -> Option<Asked> {
        let mut what = Vec::with_capacity(items.len());
        for i in items {
            what.push(match i {
                Item::Measure(def) => What::Measure(def.name.to_lowercase()),
                Item::Agg(agg, c) => What::Agg(*agg, *c),
                Item::Format(_) => return None,
            });
        }
        let mut filters = Vec::with_capacity(base.filters.len());
        for f in &base.filters {
            filters.push(self.filter_fp(f).ok()?);
        }
        Some(Asked {
            items: what,
            groups: groups.to_vec(),
            codes: Arc::new(cells.codes.to_vec()),
            cells: cells.len(),
            filters,
            rels: rel_key(base),
            applied: base.applied.clone(),
        })
    }

    /// The values of `items` in `cells`, made with those of a finer level of the visual.
    pub(super) fn level_made(
        &mut self,
        items: &[Item],
        base: &FCtx,
        groups: &[ColId],
        cells: &Combos,
    ) -> Option<InCells> {
        let near = |l: &Level| l.asked.groups == groups && l.asked.cells == cells.len();
        if !self.ctx.st.level_values.made.iter().any(near) {
            return None;
        }
        let asked = self.values_asked(items, base, groups, cells)?;
        let made = &mut self.ctx.st.level_values.made;
        let at = made.iter().position(|l| l.asked == asked)?;
        #[cfg(test)]
        TAKEN.with(|n| n.set(n.get().saturating_add(1)));
        Some(made.swap_remove(at).values)
    }

    /// The values of `items`, those of `fields`, in `cells`, and in the cells of the levels that are to be asked after them; `None`: none is.
    pub(super) fn with_levels(
        &mut self,
        (fields, items): (&[Field], &[Item]),
        base: &FCtx,
        groups: &[ColId],
        cells: &Combos,
    ) -> Option<Result<InCells, Fail>> {
        let wanted = std::mem::take(&mut self.ctx.st.level_values.wanted);
        #[cfg(test)]
        let wanted = if ALONE.with(std::cell::Cell::get) {
            Vec::new()
        } else {
            wanted
        };
        if wanted.is_empty() || self.shadow || self.ctx.st.dq_model.is_some() || !super::batch::on() {
            return None;
        }
        let group = |i: &usize| match fields.get(*i) {
            Some(Field::Group(g)) => groups.get(*g).copied(),
            _ => None,
        };
        let mut levels = vec![(groups.to_vec(), cells.again())];
        // (the finest first: each may be made of one before it)
        let mut kept: Vec<Vec<ColId>> = wanted
            .iter()
            .map(|l| l.iter().filter_map(group).collect())
            .collect();
        kept.sort_by_key(|l| std::cmp::Reverse(l.len()));
        for own in kept {
            if let Some(cells) = self.level_cells(items, base, &own) {
                levels.push((own, cells));
            }
        }
        if levels.len() < 2 {
            return None;
        }
        let mut made = match self.levels_by_plan(items, base, &levels)? {
            Ok(made) => made.into_iter(),
            Err(e) => return Some(Err(e)),
        };
        let first = made.next()?;
        for ((own, cells), values) in levels.iter().skip(1).zip(made) {
            if let Some(asked) = self.values_asked(items, base, own, cells) {
                self.ctx.st.level_values.made.push(Level { asked, values });
            }
        }
        Some(Ok(first))
    }

    /// The cells of a level grouped by `groups`, as the level lists them when it asks.
    fn level_cells(&mut self, items: &[Item], base: &FCtx, groups: &[ColId]) -> Option<Combos> {
        if groups.is_empty() {
            let mut one = Combos::new(0);
            one.push(&[]);
            return Some(one);
        }
        let of = items.iter().filter_map(|i| match i {
            Item::Measure(def) => Some(CellItem::Measure(def)),
            Item::Agg(agg, c) => Some(CellItem::Agg(*agg, *c)),
            Item::Format(_) => None,
        });
        let behind = self.rows_behind(of, &Env::new(), base, groups);
        let list =
            |eng: &mut Self| eng.combos_shown(base, groups, Narrowed::OwnWithPartner, behind.as_deref());
        let made = self.listing(true, list).ok()?;
        (made.len() <= MOST_CELLS).then_some(made)
    }
}
