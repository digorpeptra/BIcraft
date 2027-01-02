//! A filter table over columns of several tables whose rows are not every combination of their values
//! (`docs/dev/column-store.md`, "Filters on several columns together"; G491): the ranges and years a visual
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
//! `SUMMARIZECOLUMNS` by these columns gives no group that the filter does not hold (Power BI Desktop 2.161.851.0, G771). A
//! table that the filters of several of them reach sees a row where one row of the filter shows it: a respondent of two panels
//! meets a pair by one of them (the same, G986). It is what any of its rows shows, each a filter of its own
//! ([`Engine::across_mask`]).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::sync::Arc;

use super::beside::{Beside, Led};
use super::comboset::{ComboSet, Read};
use super::tuples::{Held, Tuples};
use super::{
    CCond, ColData, ColId, Combos, Engine, FCtx, FKind, Fail, Filter, Narrowed, TCol, Tab, TabId, V, hops_to,
    lineage_at, val_v,
};
use crate::preview::filters::{Cond, Item, Operand, Val};
use crate::preview::limit;

/// Most combinations of values that a condition over several tables is tried on ([`Engine::among_every_combination`]).
const MAX_COMBINATIONS: usize = 250_000;
/// Most different values of one side of a filter across a bridge: the filters around are read once for each.
const MOST_ACROSS: usize = 4096;

/// Fewest rows of a filter across a bridge that are looked for in one pass: a scan for each is less work for a few.
const FEWEST_AT_ONCE: usize = limit(8, 2);

/// Most masks kept of the filters across a bridge.
const MASKS_KEPT: usize = 4;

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
    pub(super) fn part(&self, keep: impl Fn(&ColId) -> bool) -> Together {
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

    /// The values of the columns `named` in those of `all`, its combinations, whose values of the columns of each of `there` are
    /// among the ones held there; `None`: every one is.
    pub(super) fn narrowed(
        &self,
        all: &HashSet<Vec<u32>>,
        there: &[(Vec<ColId>, HashSet<Vec<u32>>)],
        named: &HashSet<ColId>,
    ) -> Option<(Vec<ColId>, HashSet<Vec<u32>>)> {
        let places = |on: &dyn Fn(&ColId) -> bool| -> Vec<usize> {
            let at = self.cols.iter().enumerate();
            at.filter(|(_, c)| on(c)).map(|(i, _)| i).collect()
        };
        let pick = |combo: &[u32], at: &[usize]| {
            at.iter()
                .filter_map(|i| combo.get(*i).copied())
                .collect::<Vec<u32>>()
        };
        let tests: Vec<(Vec<usize>, &HashSet<Vec<u32>>)> = there
            .iter()
            .map(|(cols, held)| {
                let at = cols.iter().filter_map(|c| self.cols.iter().position(|x| x == c));
                (at.collect(), held)
            })
            .collect();
        let own = places(&|c| named.contains(c));
        let (mut left, mut kept) = (0usize, HashSet::new());
        for combo in all {
            if tests.iter().all(|(at, held)| held.contains(&pick(combo, at))) {
                left = left.saturating_add(1);
                kept.insert(pick(combo, &own));
            }
        }
        let cols = own.iter().filter_map(|i| self.cols.get(*i).copied()).collect();
        (left < all.len()).then_some((cols, kept))
    }

    pub(super) fn combos(&self) -> HashSet<Vec<u32>> {
        match &self.kept {
            Kept::Listed(kept) => kept.clone(),
            Kept::Numbered(kept) => {
                #[cfg(test)]
                WRITTEN.with(|n| n.set(n.get().saturating_add(1)));
                let columns = kept.columns();
                let row = |i: usize| columns.iter().filter_map(|c| c.get(i).copied()).collect();
                (0..kept.len()).map(row).collect()
            }
        }
    }

    /// How many combinations it keeps.
    pub(super) fn len(&self) -> usize {
        match &self.kept {
            Kept::Listed(kept) => kept.len(),
            Kept::Numbered(kept) => kept.len(),
        }
    }

    /// The columns whose values it keeps together.
    pub(super) fn columns(&self) -> &[ColId] {
        &self.cols
    }

    pub(super) fn holds(&self, combo: &Vec<u32>) -> bool {
        match &self.kept {
            Kept::Listed(kept) => kept.contains(combo),
            Kept::Numbered(kept) => kept.holds(combo.iter().copied()),
        }
    }
}

impl Engine<'_, '_> {
    /// The tables of the columns that the filter `f` of `fc` keeps together, where no table leads to all of them: they are related
    /// through a bridge. `None`: another filter.
    pub(super) fn bridged_by(&self, fc: &FCtx, f: &Filter) -> Result<Option<Vec<TabId>>, Fail> {
        let FKind::Together(k) = &f.kind else {
            return Ok(None);
        };
        let mut tables: Vec<TabId> = Vec::new();
        for c in &k.cols {
            let home = self.col_table(*c)?;
            if !tables.contains(&home) {
                tables.push(home);
            }
        }
        let path = self.expanded_in(fc, f.table);
        let led = tables.iter().all(|x| path.iter().any(|(d, _)| d == x));
        Ok((!led).then_some(tables))
    }

    /// Whether a filter of `fc` is on tables that a bridge relates.
    pub(super) fn holds_across(&self, fc: &FCtx) -> Result<bool, Fail> {
        for f in &fc.filters {
            if self.bridged_by(fc, f)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The filters of `fc` on the columns of `t` alone, which narrow the values it gives a grouping. Of a filter across a bridge that is the
    /// part on `t`: which of its rows another table's show is told of the groups, not of the values they are made of.
    pub(super) fn on_its_own(&self, fc: &FCtx, t: TabId) -> FCtx {
        let mut own = fc.on_table(t);
        own.filters
            .retain(|f| !matches!(self.bridged_by(fc, f), Ok(Some(_))));
        own
    }

    /// `fc` without the filters across a bridge all of whose columns are among `groups`: the groups listed are then held to these filters
    /// by [`Engine::combos_together`], and which rows they show need not be told before. `None`: there is none.
    pub(super) fn without_listed(&self, fc: &FCtx, groups: &[ColId]) -> Result<Option<FCtx>, Fail> {
        let mut kept = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            let told = f.cols.iter().all(|c| groups.contains(c)) && self.bridged_by(fc, f)?.is_some();
            if !told {
                kept.push(f.clone());
            }
        }
        Ok((kept.len() < fc.filters.len()).then(|| FCtx {
            filters: kept,
            ..fc.child()
        }))
    }

    /// The filters of `fc` on tables that a bridge relates, of which two or more reach `t`, by place.
    pub(super) fn across(&mut self, fc: &FCtx, t: TabId) -> Result<Vec<usize>, Fail> {
        let mut out = Vec::new();
        for (i, f) in fc.filters.iter().enumerate() {
            let Some(tables) = self.bridged_by(fc, f)? else {
                continue;
            };
            let reach = self.reached_by(fc, t)?;
            let met = (tables.iter()).filter(|x| **x == t || reach.get(**x) == Some(&true));
            if met.count() > 1 {
                out.push(i);
            }
        }
        Ok(out)
    }

    /// The tables whose filters reach `t` in `fc`.
    pub(super) fn reached_by(&mut self, fc: &FCtx, t: TabId) -> Result<Arc<Vec<bool>>, Fail> {
        if self.store.is_some() {
            return self.reach(fc, t);
        }
        let (mut seen, mut visited) = (vec![false; self.tabs.len()], vec![false; self.tabs.len()]);
        self.walk(
            fc,
            t,
            None,
            &mut visited,
            0,
            None,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut seen,
        );
        Ok(Arc::new(seen))
    }

    /// Which rows of `t` the filters of `fc` across a bridge show: those that one row of each shows, with the other filters that reach
    /// `t` through a bridge too. A filter on a table that a row of `t` leads to one row of says the same of the row whichever row of the
    /// filter shows it: it is read apart, with the others of `t`. `None`: there is no such filter.
    pub(super) fn across_mask(&mut self, fc: &FCtx, t: TabId) -> Result<Option<Arc<Vec<bool>>>, Fail> {
        let across = self.across(fc, t)?;
        if across.is_empty() {
            return Ok(None);
        }
        let led = self.expanded_in(fc, t);
        let mut own = fc.child();
        let mut at = 0usize;
        own.filters.retain(|f| {
            let place = at;
            at = at.saturating_add(1);
            across.contains(&place) || !led.iter().any(|(d, _)| *d == f.table)
        });
        // (the same for every scan of the question; the general evaluator, the judge of the tests, keeps nothing)
        let keeps = self.store.is_some();
        let mut h = std::hash::DefaultHasher::new();
        (t, super::storage::rel_key(&own)).hash(&mut h);
        for f in own.filters.iter().filter(|_| keeps) {
            (f.table, self.filter_fp(f)?).hash(&mut h);
        }
        let key = h.finish();
        if let Some((_, m)) = self.across_masks.iter().find(|(k, _)| keeps && *k == key) {
            return Ok(Some(Arc::clone(m)));
        }
        let mut all: Option<Vec<bool>> = None;
        for i in self.across(&own, t)? {
            let Some(FKind::Together(k)) = own.filters.get(i).map(|f| f.kind.clone()) else {
                continue;
            };
            let m = self.shown_across(&own, t, i, &k)?;
            super::and_into(&mut all, m);
        }
        let Some(all) = all else { return Ok(None) };
        let n = all.len();
        let m = Arc::new(all);
        self.hold_mask(&m, &move || {
            format!("the {n} rows that a filter across a bridge shows")
        })?;
        if self.across_masks.len() >= MASKS_KEPT {
            self.across_masks.remove(0);
        }
        if keeps {
            self.across_masks.push((key, Arc::clone(&m)));
        }
        Ok(Some(m))
    }

    /// The rows of `t` that a row of `k`, the filter of `fc` at the place `i`, shows.
    fn shown_across(&mut self, fc: &FCtx, t: TabId, i: usize, k: &Together) -> Result<Vec<bool>, Fail> {
        // (the table of the fewest values: a filter is made for each of them)
        let mut of: Vec<(TabId, Vec<usize>)> = Vec::new();
        for (at, c) in k.cols.iter().enumerate() {
            let home = self.col_table(*c)?;
            match of.iter_mut().find(|(x, _)| *x == home) {
                Some((_, places)) => places.push(at),
                None => of.push((home, vec![at])),
            }
        }
        let mut combos = k.combos();
        // (those that the filters on one of these columns alone leave: a cell of one member asks for its own)
        for (at, c) in k.cols.iter().enumerate() {
            for f in fc.filters.iter().filter(|f| f.cols.as_slice() == [*c]) {
                let kept = |code: u32| match &f.kind {
                    FKind::Code(x) => code == *x,
                    FKind::Codes(all) => all.get(code as usize) == Some(&true),
                    _ => true,
                };
                combos.retain(|combo| combo.get(at).is_none_or(|code| kept(*code)));
            }
        }
        self.tick(combos.len().saturating_mul(k.cols.len()))?;
        let pick = |combo: &Vec<u32>, at: &[usize]| -> Vec<u32> {
            at.iter().filter_map(|i| combo.get(*i).copied()).collect()
        };
        let different = |at: &[usize]| combos.iter().map(|c| pick(c, at)).collect::<HashSet<_>>().len();
        let Some((least, (_, own))) = of
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, at))| different(at.as_slice()))
        else {
            return super::internal();
        };
        let mut parts: HashMap<Vec<u32>, Vec<&Vec<u32>>> = HashMap::new();
        for combo in &combos {
            parts.entry(pick(combo, own)).or_default().push(combo);
        }
        if parts.len() > MOST_ACROSS {
            return super::unsupported(format!(
                "a filter of more than {MOST_ACROSS} values of tables that a bridge relates: filter one of the two tables"
            ));
        }
        let mut all = Vec::with_capacity(parts.len());
        for (value, combos) in parts {
            let mut each = fc.child();
            if i < each.filters.len() {
                each.filters.remove(i);
            }
            for (j, (home, at)) in of.iter().enumerate() {
                let cols: Vec<ColId> = at.iter().filter_map(|i| k.cols.get(*i).copied()).collect();
                let kept = match j == least {
                    true => HashSet::from([value.clone()]),
                    false => combos.iter().map(|c| pick(c, at)).collect(),
                };
                each.filters.push(Filter {
                    table: *home,
                    cols: Arc::new(cols.clone()),
                    kind: FKind::Together(Arc::new(Together::new(cols, kept))),
                });
            }
            // (three tables or more: the values of the others go together still)
            if of.len() > 2 {
                let rest: Vec<usize> = (0..k.cols.len()).filter(|i| !own.contains(i)).collect();
                let cols: Vec<ColId> = rest.iter().filter_map(|i| k.cols.get(*i).copied()).collect();
                let kept = combos.iter().map(|c| pick(c, &rest)).collect();
                let table = of
                    .iter()
                    .enumerate()
                    .find(|(j, _)| *j != least)
                    .map(|(_, (x, _))| *x);
                each.filters.extend(table.map(|table| Filter {
                    table,
                    cols: Arc::new(cols.clone()),
                    kind: FKind::Together(Arc::new(Together::new(cols, kept))),
                }));
            }
            all.push(each);
        }
        if self.store.is_some() && all.len() >= FEWEST_AT_ONCE {
            return self.shown_in_any(&all, t);
        }
        let n = self.rows(t)?;
        let mut any = vec![false; n.saturating_add(1)];
        for each in &all {
            match self.mask(each, t)? {
                None => any.fill(true),
                Some(m) => {
                    self.tick(n)?;
                    for (a, b) in any.iter_mut().zip(m.iter()) {
                        *a |= *b;
                    }
                }
            }
        }
        Ok(any)
    }

    /// The filters of `rows` over the columns `lineage` of several tables (see the module's notes).
    pub(super) fn together_filters(
        &mut self,
        fc: &FCtx,
        lineage: &[ColId],
        rows: &[Vec<V>],
    ) -> Result<Vec<Filter>, Fail> {
        self.tick(rows.len().saturating_mul(lineage.len()))?;
        let mut kept: HashSet<Vec<u32>> = HashSet::with_capacity(rows.len());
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
        self.kept_filters(fc, lineage, kept)
    }

    /// The filters of a condition over the columns `cols` of several tables that lists no values (pairs excluded): those of the
    /// combinations of all their values that it holds, as `FILTER(CROSSJOIN(VALUES(…), …), <condition>)` is in the query of a
    /// visual. A measure that changes one of these columns leaves the others the values that they have together (G1328).
    /// `None`: too many combinations to go through.
    pub(super) fn among_every_combination(
        &mut self,
        holds: &CCond,
        cols: &[ColId],
    ) -> Result<Option<Vec<Filter>>, Fail> {
        let values: Vec<Arc<ColData>> = cols
            .iter()
            .map(|c| self.col_values(*c))
            .collect::<Result<_, _>>()?;
        let sizes = values.iter().map(|d| d.values.len());
        let many = sizes.fold(1usize, |n, of| n.saturating_mul(of));
        if many == 0 || many > MAX_COMBINATIONS {
            return Ok(None);
        }
        self.tick(many.saturating_mul(cols.len()))?;
        let mut kept: HashSet<Vec<u32>> = HashSet::new();
        for place in 0..many {
            let mut left = place;
            let mut combo = Vec::with_capacity(cols.len());
            for d in &values {
                let of = d.values.len().max(1);
                combo.push(u32::try_from(left % of).unwrap_or(u32::MAX));
                left /= of;
            }
            let cells = values.iter().zip(&combo);
            if holds.holds(&cells.map(|(d, c)| V::of_code(&d.values, *c)).collect::<Vec<_>>()) {
                kept.insert(combo);
            }
        }
        self.kept_filters(&FCtx::default(), cols, kept).map(Some)
    }

    /// The filters of the combinations `kept` of codes of the columns `lineage`.
    pub(super) fn kept_filters(
        &mut self,
        fc: &FCtx,
        lineage: &[ColId],
        kept: HashSet<Vec<u32>>,
    ) -> Result<Vec<Filter>, Fail> {
        let mut tables: Vec<TabId> = Vec::new();
        for c in lineage {
            let t = self.col_table(*c)?;
            if !tables.contains(&t) {
                tables.push(t);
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
        behind: Option<&[TabId]>,
        combos: Combos,
    ) -> Result<Combos, Fail> {
        let held = GroupsHeld {
            filters: filters_over(fc, groups),
            led: self.groups_led_to(fc, groups, behind)?,
            conditions: Vec::new(),
            beside: self.beside_groups(fc, groups, &[])?,
        };
        self.combos_held(groups, combos, &held)
    }

    /// The filters of the rows `listed` over the columns `cols` of several tables, a selection or what a measure filter keeps:
    /// those the same rows give in a query, where a measure that changes one of these columns leaves the others their own values
    /// (G1328).
    pub(super) fn listed_filters(
        &mut self,
        cols: &[ColId],
        listed: &[Vec<Val>],
    ) -> Result<Vec<Filter>, Fail> {
        let rows: Vec<Vec<V>> = listed.iter().map(|r| r.iter().map(val_v).collect()).collect();
        match self.crossed_filters(cols, &rows)? {
            Some(filters) => Ok(filters),
            None => self.together_filters(&FCtx::default(), cols, &rows),
        }
    }

    /// Takes note of the conditions of `items` over columns of several tables that list no values: no filter of the context
    /// tells their combinations.
    pub(super) fn keep_over_tables(&mut self, items: &[Item]) -> Result<(), Fail> {
        let mut over = Vec::new();
        for it in items {
            let Item::Cond(c) = it else { continue };
            let of = c.operands().into_iter().map(|o| match o {
                Operand::Col { table, column } => self.col_id(table, column),
                _ => None,
            });
            let Some(cols) = of.collect::<Option<Vec<ColId>>>() else {
                continue;
            };
            let mut tables = HashSet::new();
            for c in &cols {
                tables.insert(self.col_table(*c)?);
            }
            if tables.len() > 1 && !matches!(c, Cond::In { .. }) {
                over.push((cols, c.clone()));
            }
        }
        self.over_tables = Arc::new(over);
        Ok(())
    }

    /// [`Self::combos`] of a visual's groups, those that its conditions over columns of several tables hold
    /// ([`Self::groups_over_tables`]).
    pub(super) fn combos_shown(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        narrowed: Narrowed,
        behind: Option<&[TabId]>,
    ) -> Result<Combos, Fail> {
        // (a group without the rows that every value needs is told by these)
        let under = match behind {
            None => self.listed_under(fc, groups)?,
            Some(_) => None,
        };
        let fc = under.as_ref().unwrap_or(fc);
        let combos = self.combos(fc, groups, narrowed, behind)?;
        let held = self.groups_over_tables(fc, groups, behind)?;
        self.combos_held(groups, combos, &held)
    }

    /// Which groups of a visual by `groups` its conditions over columns of several tables hold under `fc`. The rows of the
    /// facts are filtered by these conditions, and a measure that goes back to what is selected, or reads none of these rows,
    /// has a value for the other groups too: `SUMMARIZECOLUMNS` gives none of them (G1328).
    pub(super) fn groups_over_tables(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        behind: Option<&[TabId]>,
    ) -> Result<GroupsHeld, Fail> {
        let mut conditions = Vec::new();
        let over = Arc::clone(&self.over_tables);
        for (cols, cond) in over.iter() {
            // (where the visual groups by all of them: a group of some of them may hold what the condition keeps)
            let at = |c: &ColId| groups.iter().position(|g| g == c);
            let (Some(at), Some(holds)) = (
                cols.iter().map(at).collect::<Option<Vec<usize>>>(),
                self.compiled(cond, &cond.operands()),
            ) else {
                continue;
            };
            let values = cols
                .iter()
                .map(|c| self.col_values(*c))
                .collect::<Result<_, _>>()?;
            conditions.push((at, values, holds));
        }
        Ok(GroupsHeld {
            filters: filters_over(fc, groups),
            led: self.groups_led_to(fc, groups, behind)?,
            conditions,
            beside: self.beside_groups(fc, groups, &over)?,
        })
    }

    /// Those of `combos`, of the columns `groups`, that `held` holds.
    fn combos_held(&mut self, groups: &[ColId], combos: Combos, held: &GroupsHeld) -> Result<Combos, Fail> {
        if held.all() {
            return Ok(combos);
        }
        let beside = held.beside.as_ref().map_or(0, Beside::filters);
        let tests = (held.filters.len())
            .saturating_add(held.conditions.len())
            .saturating_add(held.led.len())
            .saturating_add(beside);
        self.tick(combos.len().saturating_mul(tests))?;
        let mut out = Combos::with_capacity(groups.len(), combos.len());
        combos.iter().filter(|c| held.holds(c)).for_each(|c| out.push(c));
        // (all of them: with the groups they were listed from)
        Ok(if out.len() == combos.len() { combos } else { out })
    }
}

/// The filters over columns of several tables that tell which groups a visual has: where the columns are among the groups,
/// and what is held of their values.
pub(super) struct GroupsHeld {
    filters: Vec<(Vec<usize>, Together)>,
    conditions: Vec<(Vec<usize>, Vec<Arc<ColData>>, CCond)>,
    /// Of each table given as a filter: the groups that its rows lead to.
    led: Vec<Led>,
    beside: Option<Beside>,
}

impl GroupsHeld {
    /// It leaves no group out.
    pub(super) fn all(&self) -> bool {
        self.filters.is_empty() && self.conditions.is_empty() && self.led.is_empty() && self.beside.is_none()
    }

    /// Whether it holds the group of the codes `combo`.
    pub(super) fn holds(&self, combo: &[u32]) -> bool {
        let code = |i: &usize| combo.get(*i).copied();
        self.filters
            .iter()
            .all(|(at, k)| k.holds(&at.iter().filter_map(code).collect::<Vec<_>>()))
            && self.conditions.iter().all(|(at, values, holds)| {
                let value = |(i, d): (&usize, &Arc<ColData>)| code(i).map(|c| V::of_code(&d.values, c));
                holds.holds(&at.iter().zip(values).filter_map(value).collect::<Vec<_>>())
            })
            && self.led.iter().all(|l| l.holds(combo))
            && self.beside.as_ref().is_none_or(|b| b.holds(combo))
    }
}

/// The filters of `fc` on several of the columns `groups` together, and where these are.
fn filters_over(fc: &FCtx, groups: &[ColId]) -> Vec<(Vec<usize>, Together)> {
    let mut filters = Vec::new();
    for f in &fc.filters {
        let FKind::Together(k) = &f.kind else {
            continue;
        };
        // (one of them, or none, says nothing of these together: its combinations are not gone through. What it says by a column
        // that is not grouped: [`Engine::beside_groups`])
        if k.cols.iter().filter(|c| groups.contains(c)).count() > 1 {
            let part = k.part(|c| groups.contains(c));
            let at = |c: &ColId| groups.iter().position(|g| g == c);
            filters.push((part.cols.iter().filter_map(at).collect(), part));
        }
    }
    filters
}

#[cfg(test)]
thread_local! {
    /// How many filter tables were read as codes on this thread.
    pub(super) static CODED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many filters that are numbers had their combinations written out on this thread.
    pub(super) static WRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
