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
    pub(super) fn whole_under(&self, filters: &mut Vec<Filter>, effects: &[ArgEff]) -> Vec<Filter> {
        let backs: Vec<(Option<&HashSet<ColId>>, &[Filter])> = effects
            .iter()
            .filter_map(|e| match e {
                ArgEff::Back(cols, back) => Some((cols.as_ref(), back.as_slice())),
                _ => None,
            })
            .collect();
        set_apart(filters, &backs)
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

    /// Whether the model says that filters on columns of one table stay apart (`valueFilterBehavior`).
    fn filters_are_independent(&self) -> bool {
        let said = self
            .model
            .extra
            .get("valueFilterBehavior")
            .and_then(|v| v.as_str());
        said.is_some_and(|v| v.eq_ignore_ascii_case("independent"))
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
        let is_whole = |f: &&Filter| f.is_partly_on(named) && here.iter().any(|h| h.is_same(f));
        let whole: Vec<Filter> = back.filters.iter().filter(is_whole).cloned().collect();
        if whole.is_empty() {
            return Ok(());
        }
        let other = |f: &&Filter| !matches!(f.kind, FKind::Link(_)) && !whole.iter().any(|w| w.is_same(f));
        let mut standing: Vec<Filter> = here.iter().filter(other).cloned().collect();
        self.remove_cols(&mut standing, named)?;
        for f in whole {
            let more = self.under_standing(&f, &standing, back, named)?;
            back.filters.extend(more);
        }
        Ok(())
    }

    /// What the filter `f`, partly on `named`, says of these columns under the filters `standing` on its others.
    fn under_standing(
        &mut self,
        f: &Filter,
        standing: &[Filter],
        back: &FCtx,
        named: &HashSet<ColId>,
    ) -> Result<Vec<Filter>, Fail> {
        let others: Vec<ColId> = f.cols.iter().filter(|c| !named.contains(c)).copied().collect();
        let on = |t: TabId, cols: &[ColId]| FCtx {
            filters: standing
                .iter()
                .filter(|s| s.table == t && s.cols.iter().any(|c| cols.contains(c)))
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
            own.filters.push(f.clone());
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
