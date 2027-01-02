//! A grouped scan read from a kept one instead of the table's rows (`docs/dev/kept-results.md`,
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

use std::collections::HashMap;
use std::sync::Arc;

use super::{
    Acc, Agg, ColData, ColId, Engine, Entry, EntryKey, FCtx, FKind, Fail, Filter, Lut, TabId, coarsen,
    rel_key, scan, state_of,
};

/// A kept scan is folded when it has at most one group per this many rows of the table, and the
/// columns it groups through at most one code.
const ROWS_PER_GROUP: usize = 2;

/// Rows of the table for each group of a scan made by the slicers' columns, at least.
const ROWS_PER_CHOICE: usize = 16;

/// Bytes of distinct values, for each row, that the scan by the slicers' columns makes at most: it takes some three times as long as
/// the scan of one choice, which the next clicks give back.
const BYTES_A_ROW: usize = 8;

/// Bits of distinct values put together for each row that would be read, at most, and rows for each value of a list, at least.
const BITS_A_ROW: usize = 64;
const ROWS_A_VALUE: usize = 8;

/// Filters of a column noted for one question.
const MOST_FILTERS: usize = 16;

/// Bytes to spare under which no such scan is made.
const LEAST_ROOM: usize = 1 << 20;

/// Kept scans tried for one request, of those that group by what it reads ([`Engine::telling`]).
const MAX_TRIED: usize = 4;

/// Filters made to keep the rows of several others that are known at once.
const MAX_WIDER: usize = 8;

/// A fine group's rows are not in the result.
const DROPPED: usize = scan::NO_GROUP;

/// The codes of a [`Lut`], made: for a loop over them.
#[derive(Clone, Copy)]
pub(super) struct Coded<'a>(Option<&'a [u32]>);

impl Lut {
    pub(super) fn coded(&self) -> Coded<'_> {
        Coded(self.map.as_deref())
    }
}

/// The columns of a grouping, and the filters of its scan.
type Grouping = (Vec<(ColId, Arc<Lut>)>, Vec<Filter>);

/// The bytes that a scan by some columns makes.
type Takes<'a> = dyn Fn(&[(ColId, Arc<Lut>)]) -> usize + 'a;

/// A kept scan: the columns it groups by, its filters and what it holds.
type Kept = (Vec<ColId>, Vec<u64>, Arc<Entry>);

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

/// Whether the groups of `acc` that `map` keeps are put together in less time than `n` rows are read: the distinct values of each
/// group are as many bits as the column has values, or a list of them.
fn light(acc: &Acc, map: &[usize], n: usize) -> bool {
    let kept = || map.iter().enumerate().filter(|(_, to)| **to != DROPPED);
    match acc {
        Acc::Distinct(d) => {
            kept().count().saturating_mul(d.words()).saturating_mul(64) <= n.saturating_mul(BITS_A_ROW)
        }
        Acc::Sparse(s) => {
            let values: usize = kept().map(|(g, _)| s.group(g).len()).sum();
            values.saturating_mul(ROWS_A_VALUE) <= n
        }
        _ => true,
    }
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
        let mut kept: Vec<Kept> = store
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
                        // (what is read of them is told once the groups are: [`light`])
                        Acc::Distinct(_) | Acc::Sparse(_) => true,
                        _ => false,
                    }
            })
            .map(|(k, e)| (k.groups.clone(), k.base.clone(), Arc::clone(e)))
            .collect();
        kept.sort_by_key(|(groups, _, e)| (size(e), groups.clone()));
        // (the scans of the other visuals and pages are more than are tried, and the smallest: those that cannot tell are passed over)
        let kept = self.telling(kept, t, base, fps, keys)?;
        for (groups, held, fine) in kept.into_iter().take(MAX_TRIED) {
            if let Some(e) = self.refold_from((&groups, &held, &fine), (t, n), base, fps, keys)? {
                hit();
                return Ok(Some(e));
            }
        }
        Ok(None)
    }

    /// Those of the scans `kept` that group by columns read through the same ones as what is asked for, `keys` and the filters of
    /// `base` they do not have: no other may answer. (A filter by rows may be one on a key: it is looked at when the scan is read.)
    fn telling(
        &mut self,
        mut kept: Vec<Kept>,
        t: TabId,
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Vec<Kept>, Fail> {
        if kept.len() <= MAX_TRIED {
            return Ok(kept);
        }
        let filters: Vec<(ColId, u64)> = (base.filters.iter().zip(fps))
            .filter_map(|(f, fp)| match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(_) | FKind::Codes(_), [g]) => Some((*g, *fp)),
                _ => None,
            })
            .collect();
        // the column of `t` that each is read through
        let mut through: HashMap<ColId, Option<ColId>> = HashMap::new();
        let grouped = kept.iter().flat_map(|(groups, _, _)| groups.iter().copied());
        for g in grouped.chain(filters.iter().map(|(g, _)| *g)) {
            if let std::collections::hash_map::Entry::Vacant(e) = through.entry(g) {
                e.insert(self.lut_unmade(base, t, g)?.map(|l| l.col));
            }
        }
        let of = |g: &ColId| through.get(g).copied().flatten();
        kept.retain(|(groups, held, _)| {
            let reads = |c: ColId| groups.iter().any(|g| of(g) == Some(c));
            keys.iter().all(|(_, l)| reads(l.col))
                && (filters.iter().filter(|(_, fp)| !held.contains(fp)))
                    .all(|(g, _)| of(g).is_some_and(reads))
        });
        Ok(kept)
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
    /// have been the same from one question to the next so far, or that scan would have too many groups.
    pub(super) fn by_choices(
        &mut self,
        (agg, c, d): (Agg, ColId, &ColData),
        (t, n): (TabId, usize),
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let distinct = matches!(agg, Agg::Distinct | Agg::DistinctNoBlank);
        let adds_up = matches!(
            agg,
            Agg::Sum | Agg::Avg | Agg::Count | Agg::CountBlank | Agg::CountRows | Agg::Min | Agg::Max
        );
        if !adds_up && !distinct {
            return Ok(None);
        }
        // (the first and last values of few rows are found without the order of all the values, which that scan needs)
        if matches!(agg, Agg::Min | Agg::Max) && d.derived.get().ranks.get().is_none() {
            return Ok(None);
        }
        let choices = match distinct {
            // (a bitmap of the values for each group; where a column of the grouping is told by the value itself, each is in one
            // group of it: lists as long as the values)
            true => {
                let card = Self::card_of(agg, d).max(1);
                let most = super::dense_distinct_limit().min(n.saturating_mul(BYTES_A_ROW));
                let bytes = |keys: &[(ColId, Arc<Lut>)]| {
                    let others = keys.iter().filter(|(_, l)| l.col != c);
                    let others = others.fold(1usize, |n, (_, l)| n.saturating_mul(l.card.max(1)));
                    let bytes = match keys.iter().any(|(_, l)| l.col == c) {
                        true => others.saturating_mul(card).saturating_mul(size_of::<u32>()),
                        false => others.saturating_mul(card.div_ceil(8)),
                    };
                    if bytes > most { usize::MAX } else { bytes }
                };
                self.choices_of((t, n), base, fps, keys, (&bytes, true))?
            }
            false => {
                let bytes = Self::bytes_of_sums(1);
                self.choices_of((t, n), base, fps, keys, (&bytes, false))?
            }
        };
        let Some((by, rest)) = choices else {
            return Ok(None);
        };
        let held = (rest.iter().map(|f| self.filter_fp(f))).collect::<Result<Vec<u64>, Fail>>()?;
        let Some(made) = self.entry_scan(agg, c, d, t, n, base, rest, &by)? else {
            return Ok(None);
        };
        // (read from that one, not looked for among the others: it would have been made for nothing)
        if made.by.is_none() && !by.iter().any(|(_, l)| l.has_ids()) {
            let groups: Vec<ColId> = by.iter().map(|(g, _)| *g).collect();
            if let Some(e) = self.refold_from((&groups, &held, &made), (t, n), base, fps, keys)? {
                hit();
                return Ok(Some(e));
            }
        }
        self.refold((state_of(agg, true, true), c), (t, n), base, fps, keys)
    }

    /// The bytes of the sums, counts or ends of `columns` columns by some keys: a few numbers for each group, on each thread.
    pub(super) fn bytes_of_sums(columns: usize) -> impl Fn(&[(ColId, Arc<Lut>)]) -> usize {
        let state = Self::group_bytes(Agg::Sum, 0)
            .saturating_mul(8)
            .saturating_mul(bicraft_scan::configured_threads())
            .saturating_mul(columns);
        move |keys| {
            let groups = keys.iter().map(|(_, l)| l.card.max(1));
            groups.fold(state, usize::saturating_mul)
        }
    }

    /// The grouping that serves each further choice of the slicers that were clicked, of those of `base`, beside `keys`, and the
    /// filters left to its scan. `None`: no slicer was, or it would have too many groups or take, by `bytes`, more than there is
    /// to spare. `whole`: none either where that leaves one of these slicers out, each click of which would make it again: what it
    /// holds takes longer to make than the scan of one choice.
    pub(super) fn choices_of(
        &mut self,
        (t, n): (TabId, usize),
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
        (bytes, whole): (&Takes<'_>, bool),
    ) -> Result<Option<Grouping>, Fail> {
        if n < super::SLICED_ROWS.get() || keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        // (what it takes beside the scan asked for must not have the question refused)
        let room = self.mem.room() / 2;
        if room < LEAST_ROOM {
            return Ok(None);
        }
        let mut groups = keys
            .iter()
            .fold(1usize, |n, (_, l)| n.saturating_mul(l.card.max(1)));
        // (the keys, then the slicers)
        let (mut by, mut rest): (Vec<(ColId, Arc<Lut>)>, Vec<Filter>) = (keys.to_vec(), Vec::new());
        let mut dropped = false;
        for (f, fp) in base.filters.iter().zip(fps) {
            // (a column it groups by already: the scan of all its values serves the other choices)
            if let (FKind::Code(_) | FKind::Codes(_), [g]) = (&f.kind, f.cols.as_slice())
                && keys.iter().any(|(k, _)| k == g)
                && self.chosen_again(t, *g, *fp)?
                && groups.saturating_mul(ROWS_PER_CHOICE) <= n
                && bytes(keys) <= room
            {
                dropped = true;
                continue;
            }
            let column = match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(_) | FKind::Codes(_), [g]) => Some(*g),
                _ => None,
            };
            let free = column.filter(|g| !by.iter().any(|(k, _)| k == g));
            let clicked = match free {
                Some(g) => self.chosen_again(t, g, *fp)?,
                None => false,
            };
            let lut = match free {
                Some(g) if clicked => self.group_lut(base, t, g)?.map(|l| (g, l)),
                _ => None,
            };
            let more = lut
                .as_ref()
                .map_or(usize::MAX, |(_, l)| groups.saturating_mul(l.card.max(1)));
            if let Some(key) = lut.filter(|_| more.saturating_mul(ROWS_PER_CHOICE) <= n) {
                by.push(key);
                if bytes(&by) <= room {
                    groups = more;
                    continue;
                }
                by.pop();
            }
            if clicked && whole {
                return Ok(None);
            }
            rest.push(f.clone());
        }
        // (the slicers' columns first)
        by.rotate_left(keys.len());
        Ok((dropped || by.len() > keys.len()).then_some((by, rest)))
    }

    /// Whether scans of `t` were asked for by a question before under another filter of column `g` than `fp`.
    fn chosen_again(&mut self, t: TabId, g: ColId, fp: u64) -> Result<bool, Fail> {
        let question = self.question;
        let met = self.store_mut()?.choices.entry((t, g)).or_default();
        Ok(met.with(question, fp))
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
        if !light(&fine.acc, &map, n) {
            return Ok(None);
        }
        Ok(coarsen(&fine.acc, &map, coarse_n).map(|acc| Entry { cards, by: None, acc }))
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
