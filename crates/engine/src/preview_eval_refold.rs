//! A grouped scan read from a kept one instead of the table's rows (`docs/dev/engine.md`,
//! "A kept scan that answers another question"): sales by month in one year from sales by date, by
//! category from by product.
//! Role: reuse aggregation (fast-path)
//!
//! A grouping column gives each row a code through one column of the scanned table ([`Lut`]):
//! its own codes, or the foreign key that reaches the grouping column's table. So a kept scan
//! grouped by dates holds one state per code of `Sales[Date]` or per set of them, and it answers
//! another grouping or filter reading `Sales[Date]` when each of its groups falls whole into one
//! group and on one side of the filter. That is checked over every code of the column, so nothing
//! is assumed about the tables: two dates of one kept group in two months, or a month half in the
//! filter, and the table is scanned.
//!
//! The states that add up are folded: counts, sums, first and last ranks, the rows of each value.
//!
//! The scan by dates has to come first: [`Engine::read_dates_first`] sees to it where a sum is shown
//! beside its running total or its value a year before.

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::{Combos, MAX_EXPR_DEPTH, Scope, arg, calendar_ti::takes_calendar, once::inside};
use super::cells::CellItem;
use super::{
    Acc, Agg, AggKey, ColData, ColId, Engine, Entry, EntryKey, Env, FCtx, FKind, Fail, Filter, Lut, TabId,
    coarsen, rel_key, scan, state_of,
};

/// A kept scan is folded when it has at most one group per this many rows of the table, and the
/// columns it groups through at most one code.
const ROWS_PER_GROUP: usize = 2;

/// Rows of the table for each group of a scan made by the slicers' columns, at least.
const ROWS_PER_CHOICE: usize = 16;

/// Filters of a column noted for one question.
const MOST_FILTERS: usize = 16;

/// Bytes to spare under which no such scan is made.
const LEAST_ROOM: usize = 1 << 20;

/// Kept scans tried for one request.
const MAX_TRIED: usize = 4;

/// Filters made to keep the rows of several others that are known at once.
const MAX_WIDER: usize = 8;

/// Measures looked into for what a visual reads by date, at most.
const MAX_MEASURES: usize = 64;

/// A fine group's rows are not in the result.
const DROPPED: usize = usize::MAX;

/// The codes of a [`Lut`], made: for a loop over them.
#[derive(Clone, Copy)]
pub(super) struct Coded<'a>(Option<&'a [u32]>);

impl Lut {
    pub(super) fn coded(&self) -> Coded<'_> {
        Coded(self.map.as_deref())
    }
}

/// The filters of a column that the last question asked scans of a table under ([`Engine::by_choices`]).
#[derive(Clone, Default)]
pub(super) struct Choices {
    question: u64,
    filters: Vec<u64>,
    /// A question had another filter than the one before it: a slicer was clicked.
    again: bool,
}

impl Choices {
    /// A slicer of the column was clicked.
    pub(super) fn clicked(&self) -> bool {
        self.again
    }

    /// `other`, noted by an evaluation beside this one, tells the same column.
    pub(super) fn beside(&mut self, other: &Choices) {
        if self.filters.is_empty() {
            self.filters.clone_from(&other.filters);
        }
        let others = |f: &u64| !self.filters.contains(f);
        self.again |= other.again || !other.filters.is_empty() && other.filters.iter().all(others);
    }

    /// Notes `filter`, asked by `question`: whether the column was filtered otherwise from one question to another. The
    /// different filters of one question, those of its measures, are no choices.
    fn with(&mut self, question: u64, filter: u64) -> bool {
        if self.question != question {
            self.again |= !self.filters.is_empty() && !self.filters.contains(&filter);
            self.question = question;
            self.filters.clear();
        }
        if self.filters.len() < MOST_FILTERS && !self.filters.contains(&filter) {
            self.filters.push(filter);
        }
        self.again
    }
}

impl Coded<'_> {
    /// The grouping column's code of the rows whose code in [`Lut::col`] is `x`.
    pub(super) fn code(self, x: usize) -> Option<usize> {
        match self.0 {
            Some(m) => m.get(x).map(|c| *c as usize),
            None => Some(x),
        }
    }
}

/// The states of the groups `from` of `acc`, in that order ([`DROPPED`]: a group of no row); `None`: states
/// that are not one per group.
fn picked(acc: &Acc, from: &[usize]) -> Option<Acc> {
    let counts = |v: &[u64]| from.iter().map(|g| v.get(*g).copied().unwrap_or(0)).collect();
    let sums = |v: &scan::Sums| {
        let (sums, counts) = from.iter().map(|g| v.get(*g)).unzip();
        scan::Sums::new(sums, counts)
    };
    Some(match acc {
        Acc::Rows(v) => Acc::Rows(counts(v)),
        Acc::Blanks(b) => Acc::Blanks(scan::BlankCounts {
            nonblank: counts(&b.nonblank),
            blank: counts(&b.blank),
        }),
        Acc::Cur(v) => Acc::Cur(sums(v)),
        Acc::Int(v) => Acc::Int(sums(v)),
        Acc::Ranks {
            min,
            max,
            seen,
            order,
        } => {
            let ranks = |v: &[u32], or: u32| from.iter().map(|g| v.get(*g).copied().unwrap_or(or)).collect();
            Acc::Ranks {
                min: ranks(min, u32::MAX),
                max: ranks(max, 0),
                seen: from
                    .iter()
                    .map(|g| seen.get(*g).copied().unwrap_or(false))
                    .collect(),
                order: order.clone(),
            }
        }
        _ => return None,
    })
}

/// The stride of each column of `cards` codes in the number of a group (the last varies fastest), and how
/// many groups there are.
fn strides(cards: &[usize]) -> Option<(Vec<usize>, usize)> {
    let mut out = vec![1usize; cards.len()];
    let mut n = 1usize;
    for (s, card) in out.iter_mut().zip(cards).rev() {
        *s = n;
        n = n.checked_mul((*card).max(1))?;
    }
    Some((out, n))
}

impl Engine<'_, '_> {
    /// The entry of `agg(c)` under `base` grouped by `keys`, from a kept one whose filters are
    /// some of `base`'s; `fps`: the fingerprints of `base`'s filters, in their order; `n`: the rows
    /// of the table `t`.
    pub(super) fn refold(
        &mut self,
        (agg, c): (Agg, ColId),
        (t, n): (TabId, usize),
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        // (a kept total does not know the numbers made for rows; those of the values of a column follow from these)
        if keys.iter().any(|(_, l)| l.has_ids()) {
            return Ok(None);
        }
        let by_codes = keys.iter().all(|(_, l)| !l.numbers_rows());
        if by_codes && let Some(e) = self.slice(agg, c, base, fps, keys)? {
            hit();
            return Ok(Some(e));
        }
        let rels = rel_key(base);
        let Some(store) = self.store.as_ref() else {
            return Ok(None);
        };
        let size = |e: &Entry| e.cards.iter().fold(1usize, |a, k| a.saturating_mul((*k).max(1)));
        // (and those under filters known to keep more: whether they keep all that is asked for is told code by code)
        let mut known = fps.to_vec();
        known.extend(store.wider.keys().filter(|fp| !fps.contains(fp)));
        let mut kept: Vec<(Vec<ColId>, Vec<u64>, Arc<Entry>)> = store
            .entries
            .under((agg, c), &rels, &known)
            .filter(|(k, e)| {
                e.by.is_none()
                    && k.wanted.iter().all(|w| *w == 0)
                    && size(e).saturating_mul(ROWS_PER_GROUP) <= n
                    && match &e.acc {
                        Acc::Rows(_)
                        | Acc::Blanks(_)
                        | Acc::Cur(_)
                        | Acc::Int(_)
                        | Acc::Real(..)
                        | Acc::Moments(..)
                        | Acc::Ranks { .. } => true,
                        // (the rows of each value in every group are read whole)
                        Acc::Hist(h, _) => h.counts.len().saturating_mul(ROWS_PER_GROUP) <= n,
                        Acc::Counts(k, _) => k.len().saturating_mul(ROWS_PER_GROUP) <= n,
                        _ => false,
                    }
            })
            .map(|(k, e)| (k.groups.clone(), k.base.clone(), Arc::clone(e)))
            .collect();
        kept.sort_by_key(|(groups, _, e)| (size(e), groups.clone()));
        for (groups, held, fine) in kept.into_iter().take(MAX_TRIED) {
            if let Some(e) = self.refold_from((&groups, &held, &fine), (t, n), base, fps, keys)? {
                hit();
                return Ok(Some(e));
            }
        }
        Ok(None)
    }

    /// Notes that `f`, a filter on the values of one column, was made to keep the rows of several others: a scan under it may
    /// answer what asks for fewer.
    pub(in crate::preview::general) fn is_wider(&mut self, f: &Filter) -> Result<(), Fail> {
        let fp = self.filter_fp(f)?;
        let wider = &mut self.store_mut()?.wider;
        if wider.len() >= MAX_WIDER {
            wider.clear();
        }
        wider.insert(fp, f.clone());
        Ok(())
    }

    /// The entry of `agg(c)` under `base` grouped by `keys`, cut from a scan made now by the columns of the slicers too,
    /// and kept: each further choice is then read from it, not from the rows. `None`: the filters
    /// have been the same from one question to the next so far, or that scan would have too many groups. (A distinct count is not cut so.)
    pub(super) fn by_choices(
        &mut self,
        (agg, c, d): (Agg, ColId, &ColData),
        (t, n): (TabId, usize),
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let adds_up = matches!(
            agg,
            Agg::Sum | Agg::Avg | Agg::Count | Agg::CountRows | Agg::Min | Agg::Max
        );
        if !adds_up || n < super::SLICED_ROWS.get() || keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        // (the first and last values of few rows are found without the order of all the values, which that scan needs)
        if matches!(agg, Agg::Min | Agg::Max) && d.derived.get().ranks.get().is_none() {
            return Ok(None);
        }
        // (what it takes beside the scan asked for must not have the question refused)
        let room = self.mem.room() / 2;
        if room < LEAST_ROOM {
            return Ok(None);
        }
        // (a few numbers for each group, on each thread)
        let state = Self::group_bytes(agg, 0)
            .saturating_mul(8)
            .saturating_mul(bicraft_scan::configured_threads());
        let mut groups = keys
            .iter()
            .fold(1usize, |n, (_, l)| n.saturating_mul(l.card.max(1)));
        let (mut by, mut rest): (Vec<(ColId, Arc<Lut>)>, Vec<Filter>) = (Vec::new(), Vec::new());
        let mut dropped = false;
        for (f, fp) in base.filters.iter().zip(fps) {
            // (a column it groups by already: the scan of all its values serves the other choices)
            if let (FKind::Code(_) | FKind::Codes(_), [g]) = (&f.kind, f.cols.as_slice())
                && keys.iter().any(|(k, _)| k == g)
                && self.chosen_again(t, *g, *fp)?
                && groups.saturating_mul(ROWS_PER_CHOICE) <= n
            {
                dropped = true;
                continue;
            }
            let column = match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(_) | FKind::Codes(_), [g]) => Some(*g),
                _ => None,
            };
            let free = column.filter(|g| !keys.iter().chain(&by).any(|(k, _)| k == g));
            let lut = match free {
                Some(g) if self.chosen_again(t, g, *fp)? => self.group_lut(base, t, g)?.map(|l| (g, l)),
                _ => None,
            };
            let more = lut
                .as_ref()
                .map_or(usize::MAX, |(_, l)| groups.saturating_mul(l.card.max(1)));
            let takes = more.saturating_mul(state);
            match lut.filter(|_| more.saturating_mul(ROWS_PER_CHOICE) <= n && takes <= room) {
                Some(key) => {
                    groups = more;
                    by.push(key);
                }
                None => rest.push(f.clone()),
            }
        }
        if by.is_empty() && !dropped {
            return Ok(None);
        }
        by.extend(keys.iter().cloned());
        if self.entry_scan(agg, c, d, t, n, base, rest, &by)?.is_none() {
            return Ok(None);
        }
        self.refold((state_of(agg, true, true), c), (t, n), base, fps, keys)
    }

    /// Whether scans of `t` were asked for by a question before under another filter of column `g` than `fp`.
    fn chosen_again(&mut self, t: TabId, g: ColId, fp: u64) -> Result<bool, Fail> {
        let question = self.question;
        let met = self.store_mut()?.choices.entry((t, g)).or_default();
        Ok(met.with(question, fp))
    }

    /// Moves to `base` the filters of a column of `keys` under which the scan of `agg(c)` by the others and by `own`
    /// is kept: another one, by that column too, would read the rows again.
    pub(super) fn keep_as_filters(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        own: &[ColId],
        keys: &mut Vec<AggKey>,
        base: &mut Vec<Filter>,
    ) -> Result<(), Fail> {
        let rels = rel_key(fc);
        let mut at = 0usize;
        while let Some((_, _, _, filters)) = keys.get(at) {
            let mut fps = Vec::with_capacity(base.len().saturating_add(filters.len()));
            for f in base.iter().chain(filters) {
                fps.push(self.filter_fp(f)?);
            }
            let others = keys.iter().enumerate().filter(|(i, _)| *i != at);
            let mut groups: Vec<ColId> = others.map(|(_, (g, ..))| *g).chain(own.iter().copied()).collect();
            groups.sort_unstable();
            let Some(store) = self.store.as_ref() else {
                return Ok(());
            };
            let same = |k: &EntryKey| {
                let mut kept = k.groups.clone();
                kept.sort_unstable();
                kept == groups && k.base.len() == fps.len() && k.wanted.iter().all(|w| *w == 0)
            };
            let mut kept = store.entries.under((state_of(agg, true, true), c), &rels, &fps);
            if !groups.is_empty() && kept.any(|(k, _)| same(k)) {
                let (_, _, _, filters) = keys.remove(at);
                base.extend(filters);
            } else {
                at = at.saturating_add(1);
            }
        }
        Ok(())
    }

    /// Whether a scan of `agg(c)` under just the filters of `fc` is kept, by a column through which the table
    /// reaches one of `axes`: by day, when a sum by month is asked for.
    pub(super) fn kept_finer(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        axes: &[ColId],
    ) -> Result<bool, Fail> {
        let t = self.col_table(c)?;
        let reach = self.reach(fc, t)?;
        let mut fps = Vec::new();
        for f in &fc.filters {
            if reach.get(f.table).copied().unwrap_or(true) {
                fps.push(self.filter_fp(f)?);
            }
        }
        let (rels, held) = (rel_key(fc), fps.len());
        let Some(store) = self.store.as_ref() else {
            return Ok(false);
        };
        let kept: Vec<Vec<ColId>> = store
            .entries
            .under((state_of(agg, true, true), c), &rels, &fps)
            .filter(|(k, e)| k.base.len() == held && e.by.is_none() && !k.groups.is_empty())
            .map(|(k, _)| k.groups.clone())
            .take(MAX_TRIED)
            .collect();
        let read = |eng: &mut Self, of: &[ColId]| -> Result<Vec<ColId>, Fail> {
            let mut read = Vec::with_capacity(of.len());
            for g in of {
                if reach.get(eng.col_table(*g)?).copied().unwrap_or(true) {
                    // (one no row of the table tells: read by nothing kept)
                    read.push(eng.group_lut(fc, t, *g)?.map_or(ColId::MAX, |l| l.col));
                }
            }
            Ok(read)
        };
        if kept.is_empty() {
            return Ok(false);
        }
        let asked = read(self, axes)?;
        for groups in kept {
            let finer = read(self, &groups)?;
            if asked.iter().all(|c| finer.contains(c)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The entry of `agg(c)` under `base` grouped by `keys`, cut from a kept one that groups by one column
    /// more, of which a filter of `base` keeps one code: the products of a category from the sales by
    /// category and product. Each group is one of the kept groups, so any state will do.
    fn slice(
        &mut self,
        agg: Agg,
        c: ColId,
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let rels = rel_key(base);
        for (f, fp) in base.filters.iter().zip(fps) {
            let (FKind::Code(x), [g]) = (&f.kind, f.cols.as_slice()) else {
                continue;
            };
            let mut left: Vec<u64> = fps.iter().filter(|o| *o != fp).copied().collect();
            left.sort_unstable();
            if left.len().saturating_add(1) != fps.len() || keys.iter().any(|(k, _)| k == g) {
                continue;
            }
            let Some(store) = self.store.as_ref() else {
                return Ok(None);
            };
            let like = EntryKey {
                agg,
                col: c,
                groups: Vec::new(),
                base: left,
                rels: rels.clone(),
                wanted: Vec::new(),
                terms: Vec::new(),
            };
            let kept = store.entries.beside(agg, &like).find(|(k, _)| {
                k.wanted.iter().all(|w| *w == 0)
                    && k.groups.len() == keys.len().saturating_add(1)
                    && k.groups.contains(g)
                    && keys.iter().all(|(own, _)| k.groups.contains(own))
            });
            let Some((groups, fine)) = kept.map(|(k, e)| (k.groups.clone(), Arc::clone(e))) else {
                continue;
            };
            // the place of each kept column among those asked for (`None`: the filter's)
            let at: Vec<Option<usize>> = groups
                .iter()
                .map(|k| keys.iter().position(|(own, _)| own == k))
                .collect();
            let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
            let Some((own, n)) = strides(&cards) else {
                return Ok(None);
            };
            if !super::numbered::holds(n, 24) {
                return Ok(None);
            }
            let mut from = vec![DROPPED; n];
            if let Some(by) = &fine.by {
                self.tick(by.groups())?;
                let mut codes = vec![0u32; by.columns()];
                let mut w = super::numbered::Work::default();
                for i in 0..by.groups() {
                    by.codes(i, &mut w, &mut codes);
                    let mut to = Some(0usize);
                    for (code, at) in codes.iter().zip(&at) {
                        to = match at.and_then(|k| own.get(k)) {
                            Some(stride) => {
                                to.map(|t| t.saturating_add((*code as usize).saturating_mul(*stride)))
                            }
                            None => to.filter(|_| code == x),
                        };
                    }
                    if let Some(slot) = to.and_then(|t| from.get_mut(t)) {
                        *slot = i;
                    }
                }
            } else {
                // (the same number of codes: the same groups)
                let same = at.iter().zip(&fine.cards).all(|(at, card)| {
                    at.is_none_or(|k| cards.get(k) == Some(card)) && (at.is_some() || (*x as usize) < *card)
                });
                let Some((places, _)) = strides(&fine.cards).filter(|_| same) else {
                    continue;
                };
                self.tick(n)?;
                let fixed = at.iter().zip(&places).filter(|(at, _)| at.is_none());
                let first: usize = fixed.map(|(_, p)| p.saturating_mul(*x as usize)).sum();
                for (to, slot) in from.iter_mut().enumerate() {
                    let mut place = first;
                    for (at, p) in at.iter().zip(&places) {
                        if let Some((stride, card)) = at.and_then(|k| own.get(k).zip(cards.get(k))) {
                            let code = to.checked_div(*stride).unwrap_or(0) % (*card).max(1);
                            place = place.saturating_add(code.saturating_mul(*p));
                        }
                    }
                    *slot = place;
                }
            }
            if let Some(acc) = picked(&fine.acc, &from) {
                return Ok(Some(Entry { cards, by: None, acc }));
            }
        }
        Ok(None)
    }

    /// [`Engine::refold`] from the entry `fine`, grouped by `groups` under the filters `held`.
    fn refold_from(
        &mut self,
        (groups, held, fine): (&[ColId], &[u64], &Entry),
        (t, n): (TabId, usize),
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let mut luts = Vec::with_capacity(groups.len());
        for (g, card) in groups.iter().zip(&fine.cards) {
            match self.group_lut(base, t, *g)? {
                Some(l) if l.card == *card => luts.push(l),
                _ => return Ok(None),
            }
        }
        let mut codes = 0usize;
        for l in &luts {
            codes = codes.saturating_add(self.col(l.col)?.values.len());
        }
        if codes.saturating_mul(ROWS_PER_GROUP) > n {
            return Ok(None);
        }
        // the filters the kept scan does not have, each the allowed codes of one grouping column
        let mut left: Vec<(Arc<Lut>, FKind, ColId)> = Vec::new();
        for (f, fp) in base.filters.iter().zip(fps) {
            if held.contains(fp) {
                continue;
            }
            // (rows of the calendar are its days)
            let of_rows = match &f.kind {
                FKind::Rows(m) if f.table != t => self.key_of_rows(f, m)?,
                _ => None,
            };
            let (g, kind) = match (&f.kind, f.cols.as_slice(), of_rows) {
                (FKind::Code(_) | FKind::Codes(_), [g], _) => (*g, f.kind.clone()),
                (_, _, Some((g, set))) => {
                    let mut allowed = vec![false; self.col(g)?.values.len()];
                    for code in set {
                        if let Some(a) = allowed.get_mut(code as usize) {
                            *a = true;
                        }
                    }
                    (g, FKind::Codes(Arc::new(allowed)))
                }
                _ => return Ok(None),
            };
            match self.group_lut(base, t, g)? {
                Some(l) => left.push((l, kind, g)),
                None => return Ok(None),
            }
        }
        // those that the kept scan alone has: each must keep every row that is asked for
        let mut wider: Vec<(Arc<Lut>, FKind, ColId)> = Vec::new();
        for fp in held.iter().filter(|fp| !fps.contains(fp)) {
            let of = self.store.as_ref().and_then(|s| s.wider.get(fp)).cloned();
            let Some(f) = of else { return Ok(None) };
            let (FKind::Code(_) | FKind::Codes(_), [g]) = (&f.kind, f.cols.as_slice()) else {
                return Ok(None);
            };
            match self.group_lut(base, t, *g)? {
                Some(l) => wider.push((l, f.kind.clone(), *g)),
                None => return Ok(None),
            }
        }
        let reads = |l: &Lut| luts.iter().any(|f| f.col == l.col);
        if !keys.iter().all(|(_, l)| reads(l)) || !left.iter().chain(&wider).all(|(l, _, _)| reads(l)) {
            return Ok(None);
        }
        let allows = |k: &FKind, code: usize| match k {
            FKind::Code(x) => *x as usize == code,
            FKind::Codes(a) => a.get(code).copied().unwrap_or(false),
            _ => false,
        };
        // the place of each key in a group's number (the last varies fastest), and of each kept
        // grouping column in a kept group's
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        let (Some((strides, coarse_n)), Some((places, fine_n))) = (strides(&cards), strides(&fine.cards))
        else {
            return Ok(None);
        };
        if !super::numbered::holds(coarse_n, 24) {
            return Ok(None);
        }
        // what each code of each column read adds to the number of its rows' kept group, and to that of
        // the group asked for, which has to be one for all the rows of a kept group
        let mut adds: Vec<Vec<(usize, usize)>> = Vec::with_capacity(luts.len());
        for (i, l) in luts.iter().enumerate() {
            // (columns of one table are read through one column, together)
            if luts.iter().position(|f| f.col == l.col) != Some(i) {
                continue;
            }
            // (all that is asked of it is of the column it is grouped by: its groups tell, not each of the members that
            // lead to them)
            let own = |k: &Lut| k.col == l.col;
            let by = groups.get(i).copied();
            let alone = luts.iter().filter(|f| own(f)).count() == 1
                && keys
                    .iter()
                    .filter(|(_, k)| own(k))
                    .all(|(g, k)| Some(*g) == by && k.fp == 0 && k.card == l.card)
                && left
                    .iter()
                    .chain(&wider)
                    .filter(|(k, _, _)| own(k))
                    .all(|(_, _, g)| Some(*g) == by);
            if let Some(place) = places.get(i).filter(|_| alone) {
                self.tick(l.card)?;
                let strides_of = keys.iter().zip(&strides).filter(|((_, k), _)| own(k));
                let stride: usize = strides_of.map(|(_, s)| *s).sum();
                let kept = |of: &[(Arc<Lut>, FKind, ColId)], code: usize| {
                    of.iter()
                        .filter(|(k, _, _)| own(k))
                        .all(|(_, kind, _)| allows(kind, code))
                };
                let mut add = Vec::with_capacity(l.card);
                for code in 0..l.card {
                    let to = match kept(&left, code) {
                        true if !kept(&wider, code) => return Ok(None),
                        true => code.saturating_mul(stride),
                        false => DROPPED,
                    };
                    add.push((code.saturating_mul(*place), to));
                }
                adds.push(add);
                continue;
            }
            let codes = self.col(l.col)?.values.len();
            self.tick(codes)?;
            // (fewer groups than codes, the countries of the customers: each has its place, nothing to sort)
            let mut placed: Vec<Option<usize>> = vec![None; if fine_n <= codes { fine_n } else { 0 }];
            let mut add: Vec<(usize, usize)> = Vec::with_capacity(if placed.is_empty() { codes } else { 0 });
            // (each table's codes taken out of it once, not for every code)
            let fine_of = luts.iter().zip(&places).filter(|(f, _)| own(f));
            let fine_of: Vec<_> = fine_of.map(|(f, place)| (f.coded(), *place)).collect();
            let keys_of = keys.iter().zip(&strides).filter(|((_, k), _)| own(k));
            let keys_of: Vec<_> = keys_of.map(|((_, k), stride)| (k.coded(), *stride)).collect();
            let left_of = left.iter().filter(|(f, _, _)| own(f));
            let left_of: Vec<_> = left_of.map(|(f, kind, _)| (f.coded(), kind)).collect();
            let wider_of = wider.iter().filter(|(f, _, _)| own(f));
            let wider_of: Vec<_> = wider_of.map(|(f, kind, _)| (f.coded(), kind)).collect();
            for x in 0..codes {
                let (mut from, mut to) = (0usize, 0usize);
                for (f, place) in &fine_of {
                    let Some(code) = f.code(x) else {
                        return Ok(None);
                    };
                    from = from.saturating_add(code.saturating_mul(*place));
                }
                for (k, stride) in &keys_of {
                    let Some(code) = k.code(x) else {
                        return Ok(None);
                    };
                    to = to.saturating_add(code.saturating_mul(*stride));
                }
                for (f, kind) in &left_of {
                    let Some(code) = f.code(x) else {
                        return Ok(None);
                    };
                    if !allows(kind, code) {
                        to = DROPPED;
                    }
                }
                for (f, kind) in &wider_of {
                    let Some(code) = f.code(x) else {
                        return Ok(None);
                    };
                    // (rows asked for that the kept scan did not read)
                    if to != DROPPED && !allows(kind, code) {
                        return Ok(None);
                    }
                }
                match placed.get_mut(from) {
                    Some(p @ None) => *p = Some(to),
                    Some(Some(p)) if *p == to => {}
                    Some(_) => return Ok(None),
                    None => add.push((from, to)),
                }
            }
            add.extend(
                (0..)
                    .zip(&placed)
                    .filter_map(|(from, to): (usize, _)| to.map(|t| (from, t))),
            );
            add.sort_unstable();
            add.dedup();
            if add.array_windows().any(|[a, b]| a.0 == b.0) {
                return Ok(None);
            }
            adds.push(add);
        }
        // the group of each kept group, their columns' numbers added (no row is in the others)
        let mut pairs = vec![(0usize, 0usize)];
        for add in &adds {
            let mut next = Vec::with_capacity(pairs.len().saturating_mul(add.len()));
            for (from, to) in &pairs {
                next.extend(
                    add.iter()
                        .map(|(f, t)| (from.saturating_add(*f), to.saturating_add(*t))),
                );
            }
            pairs = next;
        }
        let mut map = vec![DROPPED; fine_n];
        for (from, to) in pairs {
            if let Some(m) = map.get_mut(from) {
                *m = to;
            }
        }
        Ok(coarsen(&fine.acc, &map, coarse_n).map(|acc| Entry { cards, by: None, acc }))
    }

    /// Reads by date first the aggregations that `items` show both as they are and shifted in time
    /// (`TOTALYTD`, `CALCULATE` with a time intelligence function): that scan also holds them by
    /// any column of the date table. Each shifted one is evaluated in the first of the cells
    /// `combos` of `groups` under `base`, for the scan it leaves; its value or error is found again
    /// in its turn.
    pub(in crate::preview::general) fn read_dates_first<'e>(
        &mut self,
        items: impl Iterator<Item = CellItem<'e>>,
        base: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<(), Fail> {
        self.one_filter = false;
        // (over DirectQuery tables a second evaluation may be a second statement)
        if self.store.is_none() || self.reads_a_source() {
            return Ok(());
        }
        let mut reads = Reads::default();
        for item in items {
            match item {
                CellItem::Expr(e) => self.reads_of(e, &[], &mut reads, 0),
                CellItem::Measure(def) => {
                    if let Some(e) = &def.expr {
                        self.reads_of(e, &[], &mut reads, 0);
                    }
                }
                CellItem::Agg(agg, c) => {
                    reads.plain.push(((agg, c), Vec::new()));
                }
            }
        }
        self.one_filter = reads.one_filter();
        let Reads {
            plain, mut shifted, ..
        } = reads;
        shifted.retain(|(a, _)| plain.iter().any(|b| same_read(a, b)));
        // (a scan of every day, where there is one, holds the days up to one of the slicer's too)
        shifted.sort_by_key(|(_, e)| self.to_date(e));
        let Some(cell) = combos.get(0).filter(|_| !shifted.is_empty()) else {
            return Ok(());
        };
        let mut fc = base.child();
        for (c, code) in groups.iter().zip(cell) {
            fc.filters.push(self.codes_filter(*c, &[*code])?);
        }
        let env = Env::new();
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        // (its work is not counted: the cells count their own)
        let (work, refused) = (self.work, self.mem.refused);
        for ((a, under), e) in &shifted {
            let around = match self.under_constants(base, under) {
                Some(fc) => fc,
                None => continue,
            };
            // (its path asks for the same scan again, and finds it)
            if !matches!(self.read_period_first(*a, e, &around, groups), Ok(true)) && under.is_empty() {
                let _ = self.scalar(e, &s);
            }
        }
        self.work = work;
        self.mem.refused = refused;
        Ok(())
    }

    /// The items of a visual to compute before the others, in their turn, for what their scans give these:
    ///
    /// - those that go over the members of a column (`AVERAGEX(VALUES(Sales[Customer]), [Amount])`) and read an
    ///   aggregation that another shows as it is: that one is added up from the scan by member;
    /// - the sum or the average of a column without a blank, where another counts the rows of its table: a sum
    ///   counts what it adds ([`Engine::counted_by_sums`]).
    pub(in crate::preview::general) fn items_first(&mut self, items: &[Option<CellItem<'_>>]) -> Vec<usize> {
        if self.store.is_none() || self.reads_a_source() || items.iter().flatten().count() < 2 {
            return Vec::new();
        }
        let mut goes = Vec::with_capacity(items.len());
        let mut shown: Vec<(usize, Vec<Read>)> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let Some(item) = *item else {
                continue;
            };
            let mut reads = Reads::default();
            match item {
                CellItem::Expr(e) => self.reads_of(e, &[], &mut reads, 0),
                CellItem::Measure(def) => {
                    if let Some(e) = &def.expr {
                        self.reads_of(e, &[], &mut reads, 0);
                    }
                }
                CellItem::Agg(agg, c) => reads.plain.push(((agg, c), Vec::new())),
            }
            match self.iterates_values(item, &mut HashSet::new(), 0) {
                true => goes.push((i, reads.plain)),
                false => shown.push((i, reads.plain)),
            }
        }
        // the sums that count rows, for those that go over members too: they may count them first
        let mut first: Vec<usize> = Vec::new();
        let counts: Vec<Read> = shown
            .iter()
            .chain(&goes)
            .flat_map(|(_, reads)| reads)
            .filter(|((agg, _), _)| *agg == Agg::CountRows)
            .cloned()
            .collect();
        for (i, reads) in &shown {
            for ((agg, c), under) in reads {
                let sums = matches!(agg, Agg::Sum | Agg::Avg);
                // (a column that cannot be read says so in its turn)
                if sums && self.counts_rows(*c, under, &counts).unwrap_or(false) {
                    first.push(*i);
                    break;
                }
            }
        }
        goes.retain(|(_, reads)| {
            let mut others = shown.iter().flat_map(|(_, reads)| reads);
            others.any(|a| reads.iter().any(|b| same_read(a, b)))
        });
        first.extend(goes.into_iter().map(|(i, _)| i));
        first
    }

    /// Whether one of `counts` counts the rows of the table of `c`, a column without a blank, under `under`.
    fn counts_rows(&mut self, c: ColId, under: &[Vec<Expr>], counts: &[Read]) -> Result<bool, Fail> {
        let t = self.col_table(c)?;
        for ((_, of), other) in counts {
            if self.col_table(*of)? == t && same_filters(under, other) {
                return Ok(self.col(c)?.codes.known_blank() == Some(false));
            }
        }
        Ok(false)
    }

    /// `base` under the filters `under` of one `CALCULATE` after another, the same in every cell.
    fn under_constants(&mut self, base: &FCtx, under: &[Vec<Expr>]) -> Option<FCtx> {
        let env = Env::new();
        let mut fc = base.child();
        for filters in under {
            let filters: Vec<&Expr> = filters.iter().collect();
            let s = Scope {
                fc: &fc,
                rc: &[],
                env: &env,
                depth: 0,
                mdepth: 0,
            };
            fc = self.calc_ctx_with(&filters, Vec::new(), &s).ok()?;
        }
        Some(fc)
    }

    /// Adds to `reads` the aggregations `e` reads, through its measures, `under` the filters around it.
    fn reads_of(&mut self, e: &Expr, under: &[Vec<Expr>], reads: &mut Reads, depth: usize) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        if let Some(a) = self.direct_agg(e, &Env::new(), 0) {
            reads.plain.push((a, under.to_vec()));
            return;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let calculates = up == "CALCULATE";
                let shifts = match up.as_str() {
                    "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => true,
                    "CALCULATE" => args.iter().skip(1).flatten().any(|a| {
                        matches!(a, Expr::Call { name, .. } if takes_calendar(&name.to_ascii_uppercase()))
                            || self.compared_axis(a).is_some()
                    }),
                    _ => false,
                };
                if shifts && let Some(x) = arg(args, 0) {
                    // (one aggregation, or those of `SUM(…) / 1000`)
                    let mut inside = Reads::default();
                    self.reads_of(x, under, &mut inside, d);
                    // (one to date and one of other days, which are read otherwise under a slicer)
                    let within = |e: &Expr| self.to_date(e);
                    let own = inside.plain.into_iter();
                    for a in own.chain(inside.shifted.into_iter().map(|(a, _)| a)) {
                        let known = |(b, x): &(Read, Expr)| same_read(b, &a) && within(x) == within(e);
                        if !reads.shifted.iter().any(known) {
                            reads.shifted.push((a, e.clone()));
                        }
                    }
                    return;
                }
                if calculates {
                    // under filters that differ from cell to cell, these are other scans
                    let filters: Vec<Expr> = args.iter().skip(1).flatten().cloned().collect();
                    if let Some(x) = arg(args, 0)
                        && filters.iter().all(|f| self.constant_filter(f, 0))
                    {
                        let mut under = under.to_vec();
                        if !filters.is_empty() {
                            under.push(filters);
                        }
                        self.reads_of(x, &under, reads, d);
                    } else {
                        reads.others = true;
                    }
                    return;
                }
                for a in args.iter().flatten() {
                    self.reads_of(a, under, reads, d);
                }
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let Some(def) = self.measure_def(table.as_deref(), name) else {
                    return;
                };
                let met = (def.name.to_lowercase(), under.to_vec());
                if reads.seen.contains(&met) || reads.seen.len() >= MAX_MEASURES {
                    return;
                }
                reads.seen.push(met);
                let body = def.expr.clone();
                if let Some(body) = body {
                    self.reads_of(&body, under, reads, d);
                }
            }
            Expr::Unary { operand, .. } => self.reads_of(operand, under, reads, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.reads_of(lhs, under, reads, d);
                self.reads_of(rhs, under, reads, d);
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    self.reads_of(x, under, reads, d);
                }
            }
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    self.reads_of(&b.value, under, reads, d);
                }
                self.reads_of(body, under, reads, d);
            }
            _ => {}
        }
    }

    /// Whether `e`, a filter argument, is a condition on columns written with constants alone.
    fn constant_filter(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        if d > MAX_EXPR_DEPTH {
            return false;
        }
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Column { table, name, .. } => {
                table.is_some() && self.measure_def(table.as_deref(), name).is_none()
            }
            Expr::Name { .. } | Expr::Var { .. } => false,
            Expr::Call { name, args, .. } if !name.eq_ignore_ascii_case("ISBLANK") => {
                super::pure_function(&name.to_ascii_uppercase(), args.len())
                    && args.iter().flatten().all(|a| self.constant_filter(a, d))
            }
            _ => inside(e).into_iter().all(|x| self.constant_filter(x, d)),
        }
    }
}

/// The aggregations some expressions read.
#[derive(Default)]
struct Reads {
    /// In the cell's own filters.
    plain: Vec<Read>,
    /// Shifted in time, each with the first expression that does it.
    shifted: Vec<(Read, Expr)>,
    /// The measures looked into, each under the filters around it.
    seen: Vec<(String, Vec<Vec<Expr>>)>,
    /// Some are under filters that are not written with constants.
    others: bool,
}

impl Reads {
    /// Whether each column is read under the same filters by all of them.
    fn one_filter(&self) -> bool {
        let all = || self.plain.iter().chain(self.shifted.iter().map(|(a, _)| a));
        let same = |((_, c), under): &Read| {
            all()
                .find(|((_, other), _)| other == c)
                .is_none_or(|(_, first)| same_filters(first, under))
        };
        !self.others && all().all(same)
    }
}

/// An aggregation, and the filters of each `CALCULATE` around it, the same in every cell.
type Read = ((Agg, ColId), Vec<Vec<Expr>>);

/// Whether `a` and `b` read the same, wherever they are written.
fn same_read(a: &Read, b: &Read) -> bool {
    a.0 == b.0 && same_filters(&a.1, &b.1)
}

fn same_filters(a: &[Vec<Expr>], b: &[Vec<Expr>]) -> bool {
    let each = |(a, b): (&Vec<Expr>, &Vec<Expr>)| {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_written(a, b, 0))
    };
    a.len() == b.len() && a.iter().zip(b).all(each)
}

/// Whether two conditions written with constants ([`Engine::constant_filter`]) are written the same, their places in
/// the text aside; `false` may also say that it was not looked at.
fn same_written(a: &Expr, b: &Expr, depth: usize) -> bool {
    let d = depth.saturating_add(1);
    if d > MAX_EXPR_DEPTH {
        return false;
    }
    match (a, b) {
        (Expr::Number { text: a, .. }, Expr::Number { text: b, .. })
        | (Expr::Str { value: a, .. }, Expr::Str { value: b, .. })
        | (Expr::Date { text: a, .. }, Expr::Date { text: b, .. }) => a == b,
        (Expr::Bool { value: a, .. }, Expr::Bool { value: b, .. }) => a == b,
        (
            Expr::Column {
                table: t,
                name: a,
                variation: None,
                ..
            },
            Expr::Column {
                table: u,
                name: b,
                variation: None,
                ..
            },
        ) => t == u && a == b,
        (Expr::Call { name: f, args: a, .. }, Expr::Call { name: g, args: b, .. }) => {
            let same = |(a, b): (&Option<Expr>, &Option<Expr>)| match (a, b) {
                (Some(a), Some(b)) => same_written(a, b, d),
                (a, b) => a.is_none() && b.is_none(),
            };
            f.eq_ignore_ascii_case(g) && a.len() == b.len() && a.iter().zip(b).all(same)
        }
        (
            Expr::Unary {
                op: o, operand: a, ..
            },
            Expr::Unary {
                op: p, operand: b, ..
            },
        ) => o == p && same_written(a, b, d),
        (
            Expr::Binary {
                op: o,
                lhs: a,
                rhs: x,
                ..
            },
            Expr::Binary {
                op: p,
                lhs: b,
                rhs: y,
                ..
            },
        ) => o == p && same_written(a, b, d) && same_written(x, y, d),
        (Expr::TableCtor { rows: a, .. }, Expr::TableCtor { rows: b, .. })
        | (Expr::Tuple { items: a, .. }, Expr::Tuple { items: b, .. }) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_written(a, b, d))
        }
        _ => false,
    }
}

#[cfg(test)]
thread_local! {
    /// Entries folded this way on this thread, for the tests.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Entries folded this way so far on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn refolds() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
