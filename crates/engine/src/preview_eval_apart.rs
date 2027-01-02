//! What `ALLSELECTED` of some columns does to a filter on these columns and on others, such as the pairs of a country and a year that
//! a filter on a measure keeps: where it stands in the filters read and in those gone back to, it stays whole, and the rows of the
//! table that `ALLSELECTED` is are those it leaves with the filters on its other columns (docs/formats/dax-functions.md, "What
//! `ALLSELECTED` goes back to").
//!
//! Role: filter column table

use std::collections::HashSet;
use std::sync::Arc;

use super::{ArgEff, ColId, Engine, FCtx, FKind, Fail, Filter, Narrowed, TabId};

impl Filter {
    /// Whether it is on some of `cols` and on other columns.
    pub(super) fn is_partly_on(&self, cols: &HashSet<ColId>) -> bool {
        let on = self.cols.iter().filter(|c| cols.contains(c)).count();
        on > 0 && on < self.cols.len() && !matches!(self.kind, FKind::Link(_))
    }

    /// Whether it says what `other` says: one filter may be made twice.
    pub(super) fn is_same(&self, other: &Filter) -> bool {
        self.table == other.table
            && self.cols == other.cols
            && match (&self.kind, &other.kind) {
                (FKind::Rows(a), FKind::Rows(b)) => Arc::ptr_eq(a, b) || a == b,
                (FKind::Row(a), FKind::Row(b)) => a == b,
                (FKind::Together(a), FKind::Together(b)) => Arc::ptr_eq(a, b) || a.fp == b.fp,
                (FKind::Fact(a, i), FKind::Fact(b, j)) => Arc::ptr_eq(a, b) && i == j,
                (FKind::AsOne(a), FKind::AsOne(b)) => Arc::ptr_eq(a, b) || a.is_same(b),
                _ => false,
            }
    }
}

/// The filters of `filters` that stay whole, taken from them: on some of the columns of one of `backs` and on others, and among the
/// filters that it goes back to.
pub(super) fn set_apart(
    filters: &mut Vec<Filter>,
    backs: &[(Option<&HashSet<ColId>>, &[Filter])],
) -> Vec<Filter> {
    // (every filter goes back: none is put back in part)
    if backs.is_empty() || backs.iter().any(|(cols, _)| cols.is_none()) {
        return Vec::new();
    }
    let whole = |f: &mut Filter| {
        backs.iter().any(|(cols, back)| {
            cols.is_some_and(|cols| f.is_partly_on(cols)) && back.iter().any(|b| b.is_same(f))
        })
    };
    filters.extract_if(.., whole).collect()
}

impl Engine<'_, '_> {
    /// Takes from `filters` those that the `ALLSELECTED` among `effects` leave whole ([`set_apart`]).
    pub(super) fn whole_under(&self, fc: &mut FCtx, effects: &[ArgEff]) -> Vec<Filter> {
        let backs: Vec<(Option<&HashSet<ColId>>, &[Filter])> = effects
            .iter()
            .filter_map(|e| match e {
                ArgEff::Back(cols, back) => Some((cols.as_ref(), back.as_slice())),
                _ => None,
            })
            .collect();
        self.whole_of_backs(fc, &backs)
    }

    /// [`set_apart`] of the filters of `fc`, from which those of a cell made of what is given back are taken too.
    pub(super) fn whole_of_backs(
        &self,
        fc: &mut FCtx,
        backs: &[(Option<&HashSet<ColId>>, &[Filter])],
    ) -> Vec<Filter> {
        let whole = set_apart(&mut fc.filters, backs);
        if fc.filters.iter().any(|f| self.is_of_cell(f)) {
            let back = self.given_back(&whole, backs, (fc, &fc.filters));
            fc.filters
                .retain(|f| !(self.is_of_cell(f) && back.made(f.table, f.cols.iter())));
        }
        whole
    }

    /// The filters `back`, gone back to, on `cols` (`None`: all of them), projected on those columns; those of `whole` are left out.
    pub(super) fn of_back(
        &mut self,
        back: Vec<Filter>,
        cols: Option<&HashSet<ColId>>,
        whole: &[Filter],
    ) -> Result<Vec<Filter>, Fail> {
        let Some(set) = cols else {
            return Ok(back);
        };
        let mut out = Vec::new();
        for f in back {
            if f.is_partly_on(set) {
                if whole.iter().any(|w| w.is_same(&f)) {
                    continue;
                }
                let others: HashSet<ColId> = f.cols.iter().filter(|c| !set.contains(c)).copied().collect();
                out.extend(self.project(&f, &others)?);
            } else if f.cols.iter().all(|c| set.contains(c)) {
                out.push(f);
            }
        }
        Ok(out)
    }

    /// The columns whose filters `effects` take away in `fc`; `None`: all of them.
    pub(super) fn freed_in(&self, effects: &[ArgEff], fc: &FCtx) -> Option<HashSet<ColId>> {
        let mut freed = HashSet::new();
        for e in effects {
            match e {
                ArgEff::RemoveAll => return None,
                ArgEff::Remove(cols) => freed.extend(cols.iter().copied()),
                ArgEff::Reaching(t) => freed.extend(self.reaching_cols(fc, *t)),
                ArgEff::LookedUp(t) => freed.extend(self.lookup_cols(fc, *t)),
                ArgEff::Set {
                    filters,
                    keep: false,
                    also_remove,
                } => {
                    freed.extend(filters.iter().flat_map(|f| f.cols.iter().copied()));
                    freed.extend(also_remove.iter().copied());
                }
                ArgEff::Set { .. } | ArgEff::Back(..) | ArgEff::Rel(..) => {}
            }
        }
        Some(freed)
    }

    /// What is left of the filters `whole` beside arguments that take away those on `freed` (`None`: on every column), which take
    /// nothing from the columns `named` by `ALLSELECTED`.
    pub(super) fn left_whole(
        &mut self,
        mut whole: Vec<Filter>,
        freed: Option<HashSet<ColId>>,
        named: &HashSet<ColId>,
    ) -> Result<Vec<Filter>, Fail> {
        if whole.is_empty() {
            return Ok(whole);
        }
        let mut gone = freed.unwrap_or_else(|| whole.iter().flat_map(|f| f.cols.iter().copied()).collect());
        gone.retain(|c| !named.contains(c));
        self.remove_cols(&mut whole, &gone)?;
        Ok(whole)
    }

    /// The filters under which `ALLSELECTED` of the columns `named` is read as a table in `fc`: those gone back to, and what the
    /// ones it leaves whole say under the filters that stand on their other columns.
    pub(super) fn back_for_rows(&mut self, fc: &FCtx, named: &HashSet<ColId>) -> Result<FCtx, Fail> {
        let mut back = self.back_of(fc);
        Self::check_told(&back, None)?;
        if !self.all_written(fc) {
            self.narrow_back(&fc.filters, &mut back, named)?;
        }
        Ok(back)
    }

    /// Adds to `back` what its filters partly on `named` say under the others of `here`, where they stand too. (None of Power BI
    /// Desktop's answers tells of a filter that a row iterated has cut: it is not here any more, and says what it said.)
    /// Nothing in a model whose filters are independent, as those BIcraft makes: there it stays as it is (G1489).
    pub(super) fn narrow_back(
        &mut self,
        here: &[Filter],
        back: &mut FCtx,
        named: &HashSet<ColId>,
    ) -> Result<(), Fail> {
        if self.filters_are_independent() {
            return Ok(());
        }
        self.narrow_to_led(here, back, named)?;
        let is_whole = |f: &&Filter| f.is_partly_on(named) && here.iter().any(|h| h.is_same(f));
        let whole: Vec<Filter> = back.filters.iter().filter(is_whole).cloned().collect();
        if whole.is_empty() {
            return Ok(());
        }
        let other = |f: &&Filter| !matches!(f.kind, FKind::Link(_)) && !whole.iter().any(|w| w.is_same(f));
        // (what the cell says of these filters is no filter on their others)
        let other = |f: &&Filter| other(f) && !self.is_of_cell(f);
        let mut standing: Vec<Filter> = here.iter().filter(other).cloned().collect();
        self.remove_cols(&mut standing, named)?;
        for f in whole {
            let more = self.under_standing(&f, &standing, back, (named, false))?;
            back.filters.extend(more);
        }
        Ok(())
    }

    /// The tables all of whose columns are `named` that the rows kept by `f` lead to, by the relationships of `fc`, where `f` is a
    /// table given as a filter (`FILTER(Sales, …)`), on no column named: it filters these too, as the columns of one table that it is
    /// with them. None: another filter, or one that `filters` does not have on the tables it leads to.
    pub(super) fn led_by(
        &self,
        f: &Filter,
        (fc, filters): (&FCtx, &[Filter]),
        named: &HashSet<ColId>,
    ) -> Vec<TabId> {
        if !self.is_of_rows(f, fc, filters) || f.cols.iter().any(|c| named.contains(c)) {
            return Vec::new();
        }
        let tables = self.expanded_in(fc, f.table).into_iter().map(|(t, _)| t);
        tables
            .filter(|t| *t != f.table && self.table_cols(*t).iter().all(|c| named.contains(c)))
            .collect()
    }

    /// Whether `f` is the rows of a table given as a filter, which filters with them the tables they lead to: `filters` tell it of one.
    pub(super) fn is_of_rows(&self, f: &Filter, fc: &FCtx, filters: &[Filter]) -> bool {
        match f.kind {
            FKind::Fact(_, i) => i == 0,
            FKind::Rows(_) => {
                let whole = |g: &Filter| {
                    matches!(g.kind, FKind::Rows(_)) && g.cols.len() == self.table_cols(g.table).len()
                };
                let led = self.expanded_in(fc, f.table);
                let led = |t: TabId| t != f.table && led.iter().any(|(x, _)| *x == t);
                whole(f) && filters.iter().any(|g| led(g.table) && whole(g))
            }
            _ => false,
        }
    }

    /// Adds to `back`, for each table given as a filter that stands in `here` too, the rows of the tables `named` that its rows lead
    /// to under the filters on the other columns: under the sales of two units, the days that the land of the row had such a sale.
    fn narrow_to_led(
        &mut self,
        here: &[Filter],
        back: &mut FCtx,
        named: &HashSet<ColId>,
    ) -> Result<(), Fail> {
        let stands = |f: &&Filter| here.iter().any(|h| h.is_same(f));
        let mut found: Vec<(Filter, Vec<TabId>)> = Vec::new();
        for f in back.filters.iter().filter(stands) {
            let led = self.led_by(f, (back, &back.filters), named);
            if !led.is_empty() {
                found.push((f.clone(), led));
            }
        }
        if found.is_empty() {
            return Ok(());
        }
        let others = here
            .iter()
            .filter(|f| !matches!(f.kind, FKind::Link(_)) && !self.is_of_cell(f));
        let mut standing: Vec<Filter> = others.cloned().collect();
        self.remove_cols(&mut standing, named)?;
        let under = FCtx {
            filters: standing,
            rels: back.rels.clone(),
            ..FCtx::default()
        };
        let around = FCtx {
            rels: back.rels.clone(),
            ..FCtx::default()
        };
        for (f, led) in found {
            let Some(rows) = self.mask(&under, f.table)? else {
                continue;
            };
            let mut rows = rows.to_vec();
            // (the rows of the facts, never a blank one; that of a table they lead to is as its filter says)
            if let (FKind::Fact(..), Some(blank)) = (&f.kind, rows.last_mut()) {
                *blank = false;
            }
            let more = self.rows_filters(&around, f.table, rows)?;
            let on_led = |m: &Filter| matches!(m.kind, FKind::Rows(_)) && led.contains(&m.table);
            back.filters.extend(more.into_iter().filter(on_led));
        }
        Ok(())
    }

    /// `fc` as the groups by `groups` are listed in it: with what its filters on columns of several tables say of the tables grouped
    /// under the filters on the others. By year, under pairs of a land and a year and a filter on the land, the years are those of the
    /// land, whatever a measure gives in the others (Power BI Desktop 2.161.851.0, G1489). `None`: as it is.
    pub(super) fn listed_under(&mut self, fc: &FCtx, groups: &[ColId]) -> Result<Option<FCtx>, Fail> {
        if groups.is_empty() || !fc.filters.iter().any(|f| matches!(f.kind, FKind::Together(_))) {
            return Ok(None);
        }
        let mut named = HashSet::new();
        for g in groups {
            named.extend(self.table_cols(self.col_table(*g)?));
        }
        let over = |f: &&Filter| matches!(f.kind, FKind::Together(_)) && f.is_partly_on(&named);
        let pairs: Vec<Filter> = fc.filters.iter().filter(over).cloned().collect();
        let apart = |f: &&Filter| !matches!(f.kind, FKind::Link(_) | FKind::Together(_) | FKind::AsOne(_));
        let standing: Vec<Filter> = fc.filters.iter().filter(apart).cloned().collect();
        let mut more = Vec::new();
        for f in pairs {
            more.extend(self.under_standing(&f, &standing, fc, (&named, true))?);
        }
        if more.is_empty() {
            return Ok(None);
        }
        let mut under = fc.child();
        under.filters.extend(more);
        Ok(Some(under))
    }

    /// What the filter `f`, partly on `named`, says of these columns under the filters `standing` on its others; `tables`: under all
    /// those on the tables of these others.
    fn under_standing(
        &mut self,
        f: &Filter,
        standing: &[Filter],
        back: &FCtx,
        (named, tables): (&HashSet<ColId>, bool),
    ) -> Result<Vec<Filter>, Fail> {
        let others: Vec<ColId> = f.cols.iter().filter(|c| !named.contains(c)).copied().collect();
        let on = |t: TabId, cols: &[ColId]| FCtx {
            filters: standing
                .iter()
                .filter(|s| s.table == t && (tables || s.cols.iter().any(|c| cols.contains(c))))
                .cloned()
                .collect(),
            rels: back.rels.clone(),
            ..FCtx::default()
        };
        let FKind::Together(pairs) = &f.kind else {
            let mut own = on(f.table, &others);
            if own.filters.is_empty() {
                return Ok(Vec::new());
            }
            match &f.kind {
                // (it says nothing by itself: the filters that it is do)
                FKind::AsOne(k) => own.filters.extend_from_slice(k.filters()),
                _ => own.filters.push(f.clone()),
            }
            let rows = self.mask(&own, f.table)?;
            return Ok(rows
                .map(|m| Filter {
                    table: f.table,
                    cols: Arc::clone(&f.cols),
                    kind: FKind::Rows(m),
                })
                .into_iter()
                .collect());
        };
        let mut tables: Vec<(TabId, Vec<ColId>)> = Vec::new();
        for c in others {
            let t = self.col_table(c)?;
            match tables.iter_mut().find(|(of, _)| *of == t) {
                Some((_, cols)) => cols.push(c),
                None => tables.push((t, vec![c])),
            }
        }
        // (the combinations of the other columns of each table that are there)
        let mut there: Vec<(Vec<ColId>, HashSet<Vec<u32>>)> = Vec::new();
        for (t, cols) in tables {
            let own = on(t, &cols);
            if own.filters.is_empty() {
                continue;
            }
            let held = match cols.as_slice() {
                [c] => self
                    .values_codes(&own, *c, true)?
                    .iter()
                    .map(|k| vec![*k])
                    .collect(),
                _ => {
                    let combos = self.combos(&own, &cols, Narrowed::All, None)?;
                    combos.iter().map(<[u32]>::to_vec).collect()
                }
            };
            there.push((cols, held));
        }
        let all = pairs.combos();
        self.tick(all.len().saturating_mul(pairs.columns().len()))?;
        let Some((cols, kept)) = pairs.narrowed(&all, &there, named) else {
            return Ok(Vec::new());
        };
        let around = FCtx {
            rels: back.rels.clone(),
            ..FCtx::default()
        };
        self.kept_filters(&around, &cols, kept)
    }
}
