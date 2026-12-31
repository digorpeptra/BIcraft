//! A filter table over columns of several tables whose rows are not every combination of their values
//! (`docs/dev/storage-engine.md`, "Values kept together"; G491): the ranges and years a visual
//! filtered by a measure keeps, `TREATAS({("A", 2024), ("B", 2025)}, Product[Range], 'Date'[Year])`.
//! Role: filter table column
//!
//! Each table keeps the rows with a value of its own columns the filter holds, as for a filter on these
//! alone. That lets ("A", 2025) through. So a table that leads to several of them, the sales, also
//! keeps its rows by the values together ([`FKind::Together`]): those whose range and year are a row
//! of the filter. A table that leads to some of them alone is filtered by their part, and one that leads to
//! another table filtered by as many columns is filtered through it, as `preview_eval_cross.rs`
//! applies the selections of a page.
//!
//! Where no table leads to all of them (respondents in several panels, through a bridge), each is filtered by its part, and
//! `SUMMARIZECOLUMNS` by these columns gives no group that the filter does not hold (Power BI Desktop 2.161.851.0, G771).

use std::collections::HashSet;
use std::hash::{Hash as _, Hasher as _};
use std::sync::Arc;

use super::comboset::{ComboSet, Read};
use super::tuples::{Held, Tuples};
use super::{ColId, Combos, Engine, FCtx, FKind, Fail, Filter, TCol, Tab, TabId, V, hops_to, lineage_at};
use crate::preview::limit;

/// Fewest rows of a table held as codes whose filters are made from them.
const MIN_CODED: usize = limit(64, 2);

/// The combinations of codes of several columns that a filter keeps.
#[derive(Debug)]
pub(super) struct Together {
    cols: Vec<ColId>,
    kept: Kept,
    pub(super) fp: u64,
}

#[derive(Debug)]
enum Kept {
    /// As the general evaluator reads them, and when their numbers pass 64 bits.
    Listed(HashSet<Vec<u32>>),
    Numbered(ComboSet),
}

impl Together {
    fn new(cols: Vec<ColId>, kept: HashSet<Vec<u32>>) -> Together {
        // (whatever the order of the combinations)
        let one = |combo: &Vec<u32>| {
            let mut h = std::hash::DefaultHasher::new();
            combo.hash(&mut h);
            h.finish()
        };
        let all = kept.iter().map(one).fold(0u64, u64::wrapping_add);
        let mut h = std::hash::DefaultHasher::new();
        (&cols, kept.len(), all).hash(&mut h);
        Together {
            cols,
            kept: Kept::Listed(kept),
            fp: h.finish(),
        }
    }

    fn numbered(cols: Vec<ColId>, kept: ComboSet) -> Together {
        let mut h = std::hash::DefaultHasher::new();
        (&cols, kept.ids()).hash(&mut h);
        Together {
            cols,
            kept: Kept::Numbered(kept),
            fp: h.finish(),
        }
    }

    /// The combinations on the columns `keep` alone.
    fn part(&self, keep: impl Fn(&ColId) -> bool) -> Together {
        let at: Vec<usize> = (0..self.cols.len())
            .filter(|i| self.cols.get(*i).is_some_and(&keep))
            .collect();
        let cols = at.iter().filter_map(|i| self.cols.get(*i).copied()).collect();
        let pick = |combo: &Vec<u32>| at.iter().filter_map(|i| combo.get(*i).copied()).collect();
        match &self.kept {
            Kept::Listed(kept) => Together::new(cols, kept.iter().map(pick).collect()),
            Kept::Numbered(kept) => match kept.part(&at) {
                Some(part) => Together::numbered(cols, part),
                None => Together::new(cols, self.combos().iter().map(pick).collect()),
            },
        }
    }

    fn combos(&self) -> HashSet<Vec<u32>> {
        match &self.kept {
            Kept::Listed(kept) => kept.clone(),
            Kept::Numbered(kept) => {
                let columns = kept.columns();
                let row = |i: usize| columns.iter().filter_map(|c| c.get(i).copied()).collect();
                (0..kept.len()).map(row).collect()
            }
        }
    }

    fn holds(&self, combo: &Vec<u32>) -> bool {
        match &self.kept {
            Kept::Listed(kept) => kept.contains(combo),
            Kept::Numbered(kept) => kept.holds(combo.iter().copied()),
        }
    }
}

impl Engine<'_, '_> {
    /// The filters of `rows` over the columns `lineage` of several tables (see the module's notes).
    pub(super) fn together_filters(
        &mut self,
        fc: &FCtx,
        lineage: &[ColId],
        rows: &[Vec<V>],
    ) -> Result<Vec<Filter>, Fail> {
        self.tick(rows.len().saturating_mul(lineage.len()))?;
        let mut kept: HashSet<Vec<u32>> = HashSet::with_capacity(rows.len());
        let mut tables: Vec<TabId> = Vec::new();
        for c in lineage {
            let t = self.col_table(*c)?;
            if !tables.contains(&t) {
                tables.push(t);
            }
        }
        for r in rows {
            let mut combo = Vec::with_capacity(lineage.len());
            for (c, v) in lineage.iter().zip(r) {
                combo.extend(self.code_of(*c, v)?);
            }
            // (a value its column does not hold: the row filters as none)
            if combo.len() == lineage.len() {
                kept.insert(combo);
            }
        }
        // (the general evaluator, without the storage engine, looks each row's combination up as it is)
        let numbered = match self.store.is_some() {
            true => self.combo_set(lineage, &kept)?,
            false => None,
        };
        let all = match numbered {
            Some(ids) => Together::numbered(lineage.to_vec(), ids),
            None => Together::new(lineage.to_vec(), kept),
        };
        self.filters_of(fc, &tables, &all)
    }

    /// The combinations `kept` of codes of the columns `cols`, by number.
    pub(super) fn combo_set(
        &mut self,
        cols: &[ColId],
        kept: &HashSet<Vec<u32>>,
    ) -> Result<Option<ComboSet>, Fail> {
        let mut cards = Vec::with_capacity(cols.len());
        for c in cols {
            cards.push(self.col(*c)?.values.len().max(1) as u64);
        }
        let code = |i: usize| kept.iter().map(move |combo| combo.get(i).copied().unwrap_or(0));
        let columns: Vec<Vec<u32>> = (0..cols.len()).map(|i| code(i).collect()).collect();
        let columns: Vec<&[u32]> = columns.iter().map(Vec::as_slice).collect();
        Ok(ComboSet::of(cards, &columns))
    }

    /// The filters of `tab`, rows over several columns of the model `lineage`, when each is held as its
    /// column's codes: what its values would give, no value being built or looked up.
    pub(super) fn coded_filters(
        &mut self,
        fc: &FCtx,
        tab: &Tab,
        lineage: &[ColId],
    ) -> Result<Option<Vec<Filter>>, Fail> {
        let Tab::Tuples { cols, rows, .. } = tab else {
            return Ok(None);
        };
        if self.store.is_none() || lineage.len() < 2 || rows.len() < MIN_CODED {
            return Ok(None);
        }
        let (mut held, mut cards, mut tables) = (Vec::new(), Vec::new(), Vec::new());
        for c in lineage {
            let at = lineage_at(cols, *c);
            let Some(codes) = at.and_then(|at| rows.codes_of(at, *c)) else {
                return Ok(None);
            };
            // (two codes of one key are one value to a lookup)
            if !self.own_keys(*c)? {
                return Ok(None);
            }
            held.push(Arc::clone(codes));
            cards.push(self.col(*c)?.values.len().max(1) as u64);
            let t = self.col_table(*c)?;
            if !tables.contains(&t) {
                tables.push(t);
            }
        }
        let n = rows.len();
        self.tick(n.saturating_mul(lineage.len()))?;
        let _numbers = self.charge_bytes(
            &move || format!("the {n} combinations of a filter"),
            n.saturating_mul(8),
        )?;
        let columns: Vec<&[u32]> = held.iter().map(|c| c.as_slice()).collect();
        let Some(kept) = ComboSet::of(cards, &columns) else {
            return Ok(None);
        };
        self.keep_charge(&move || format!("a filter of {n} combinations"), kept.bytes())?;
        #[cfg(test)]
        CODED.with(|c| c.set(c.get().saturating_add(1)));
        let all = Together::numbered(lineage.to_vec(), kept);
        if let [t] = tables.as_slice() {
            let rows = self.rows(*t)?;
            let m = Arc::new(self.together_mask(fc, *t, &all, rows)?);
            self.hold_mask(&m, &move || format!("a filter on the {rows} rows of a table"))?;
            return Ok(Some(vec![Filter {
                table: *t,
                cols: Arc::new(all.cols),
                kind: FKind::Rows(m),
            }]));
        }
        self.filters_of(fc, &tables, &all).map(Some)
    }

    /// The filters of the combinations `all` over the columns of `tables`: on each table, and those that
    /// keep them together where they are not every combination of the tables' rows.
    fn filters_of(&mut self, fc: &FCtx, tables: &[TabId], all: &Together) -> Result<Vec<Filter>, Fail> {
        let mut out = Vec::new();
        let mut crossed = 1usize;
        for t in tables {
            let mut cols = Vec::new();
            for c in &all.cols {
                if self.col_table(*c)? == *t {
                    cols.push(*c);
                }
            }
            let part = all.part(|c| cols.contains(c));
            let named = part.cols.iter().map(|c| TCol::of(*c)).collect();
            let own = match &part.kept {
                Kept::Listed(kept) => {
                    let mut own = Vec::with_capacity(kept.len());
                    for combo in kept {
                        let values = part.cols.iter().zip(combo);
                        own.push(
                            values
                                .map(|(c, code)| self.value_of_code(*c, *code))
                                .collect::<Result<_, _>>()?,
                        );
                    }
                    Tab::tuples(named, own)
                }
                Kept::Numbered(kept) => {
                    crossed = crossed.saturating_mul(kept.len());
                    let mut held = Vec::with_capacity(part.cols.len());
                    for (c, codes) in part.cols.iter().zip(kept.columns()) {
                        held.push(Held::Codes {
                            col: *c,
                            data: self.col(*c)?,
                            codes: Arc::new(codes),
                        });
                    }
                    Tab::Tuples {
                        cols: Arc::new(named),
                        rows: Tuples::of_cols(held),
                        levels: None,
                    }
                }
            };
            out.extend(self.tab_filters(fc, &own)?);
        }
        // (every combination of the tables' rows: [`Engine::crossed_filters`] found the listed ones)
        if matches!(&all.kept, Kept::Numbered(kept) if kept.len() == crossed) {
            return Ok(out);
        }
        // the filtered tables each table leads to
        let led: Vec<Vec<TabId>> = (0..self.tabs.len())
            .map(|t| {
                let path = self.expanded_in(fc, t);
                let there = |x: &&TabId| path.iter().any(|(d, _)| d == *x);
                tables.iter().filter(there).copied().collect()
            })
            .collect();
        for (t, reached) in led.iter().enumerate() {
            let through = |d: TabId| d != t && led.get(d).is_some_and(|r| r == reached);
            if reached.len() < 2 || self.expanded_in(fc, t).iter().any(|(d, _)| through(*d)) {
                continue;
            }
            let mut cols = Vec::new();
            for c in &all.cols {
                if reached.contains(&self.col_table(*c)?) {
                    cols.push(*c);
                }
            }
            let part = all.part(|c| cols.contains(c));
            out.push(Filter {
                table: t,
                cols: Arc::new(part.cols.clone()),
                kind: FKind::Together(Arc::new(part)),
            });
        }
        // (no table leads to all of them, as across a many-to-many relationship: each is filtered by its part, and a
        // grouping by these columns still has no group that the filter does not hold, [`Engine::combos_together`])
        if !led.iter().any(|reached| reached.len() == tables.len())
            && let Some(t) = tables.first()
        {
            out.push(Filter {
                table: *t,
                cols: Arc::new(all.cols.clone()),
                kind: FKind::Together(Arc::new(all.part(|_| true))),
            });
        }
        Ok(out)
    }

    /// Which of the `n` rows of `t` (the last one its blank row) `k` keeps in `fc`. A column `t` does not
    /// lead to there filters nothing.
    pub(super) fn together_mask(
        &mut self,
        fc: &FCtx,
        t: TabId,
        k: &Together,
        n: usize,
    ) -> Result<Vec<bool>, Fail> {
        let path = self.expanded_in(fc, t);
        let mut there = Vec::new();
        for c in &k.cols {
            if let Some(hops) = hops_to(&path, self.col_table(*c)?) {
                there.push((*c, hops));
            }
        }
        let cols: Vec<ColId> = there.iter().map(|(c, _)| *c).collect();
        let whole = cols.len() == k.cols.len();
        let some = (!whole).then(|| k.part(|c| cols.contains(c)));
        let part = some.as_ref().unwrap_or(k);
        if let Kept::Numbered(kept) = &part.kept {
            let mut read = Vec::with_capacity(there.len());
            for (c, hops) in &there {
                // (through one key where one way leads there, as a grouping by it is read)
                read.push(match self.group_lut(fc, t, *c)? {
                    Some(l) => {
                        let through = (l.reads() != *c).then(|| Arc::clone(&l));
                        Read::Code(self.col(l.reads())?, through)
                    }
                    None => Read::Led(self.col(*c)?, self.leads(t, hops.clone())?),
                });
            }
            self.tick_scan(n)?;
            if let Some(m) = kept.rows(n, &read) {
                return Ok(m);
            }
        }
        let mut read = Vec::new();
        for (c, hops) in there {
            let led = match self.col_table(c)? == t {
                true => None,
                false => Some(self.leads(t, hops)?),
            };
            read.push((self.col(c)?, led));
        }
        self.tick(n.saturating_mul(cols.len().max(1)))?;
        let mut combo = Vec::with_capacity(cols.len());
        Ok((0..=n)
            .map(|row| {
                combo.clear();
                for (d, led) in &read {
                    let at = match led {
                        None => row,
                        Some(l) => l.get(row).map_or(usize::MAX, |r| *r as usize),
                    };
                    // (no row, or past them: the blank row)
                    combo.push(d.codes.get(at).unwrap_or(0));
                }
                part.holds(&combo)
            })
            .collect())
    }

    /// What is left of `f`, a filter of the values `k` together, once the columns `removed` are filtered no
    /// more; `None`: the filters on each table say it all.
    pub(super) fn together_left(
        &self,
        f: &Filter,
        k: &Together,
        removed: &HashSet<ColId>,
    ) -> Result<Option<Filter>, Fail> {
        let part = k.part(|c| !removed.contains(c));
        let mut tables = HashSet::new();
        for c in &part.cols {
            tables.insert(self.col_table(*c)?);
        }
        Ok((tables.len() > 1).then(|| Filter {
            table: f.table,
            cols: Arc::new(part.cols.clone()),
            kind: FKind::Together(Arc::new(part)),
        }))
    }

    /// Those of `combos`, combinations of the grouping columns `groups`, that the filters of `fc` on several
    /// of these columns together keep.
    pub(super) fn combos_together(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        combos: Combos,
    ) -> Result<Combos, Fail> {
        let mut filters: Vec<(Vec<usize>, Together)> = Vec::new();
        for f in &fc.filters {
            if let FKind::Together(k) = &f.kind {
                let part = k.part(|c| groups.contains(c));
                if part.cols.len() > 1 {
                    let at = |c: &ColId| groups.iter().position(|g| g == c);
                    filters.push((part.cols.iter().filter_map(at).collect(), part));
                }
            }
        }
        if filters.is_empty() {
            return Ok(combos);
        }
        self.tick(combos.len().saturating_mul(filters.len()))?;
        let mut out = Combos::with_capacity(groups.len(), combos.len());
        let mut key = Vec::new();
        for combo in combos.iter() {
            let held = filters.iter().all(|(at, k)| {
                key.clear();
                key.extend(at.iter().filter_map(|i| combo.get(*i).copied()));
                k.holds(&key)
            });
            if held {
                out.push(combo);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
thread_local! {
    /// How many filter tables were read as codes on this thread.
    pub(super) static CODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
