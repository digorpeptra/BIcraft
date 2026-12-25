//! A grouped scan read from a kept one instead of the table's rows (`docs/storage-engine.md`,
//! "Sums by date hold the sums by month"): sales by month in one year from sales by date, by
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

use super::super::{Combos, MAX_EXPR_DEPTH, Scope, arg, calendar_ti::takes_calendar};
use super::cells::CellItem;
use super::{
    Acc, Agg, ColId, Engine, Entry, EntryKey, Env, FCtx, FKind, Fail, Lut, TabId, coarsen, rel_key, scan,
};

/// A kept scan is folded when it has at most one group per this many rows of the table, and the
/// columns it groups through at most one code.
const ROWS_PER_GROUP: usize = 2;

/// Kept scans tried for one request.
const MAX_TRIED: usize = 4;

/// A fine group's rows are not in the result.
const DROPPED: usize = usize::MAX;

impl Lut {
    /// The grouping column's code of the rows whose code in [`Lut::col`] is `x`.
    pub(super) fn code(&self, x: usize) -> Option<usize> {
        match &self.map {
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
        // (a kept total does not know the numbers made for rows)
        if keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        if let Some(e) = self.slice(agg, c, base, fps, keys)? {
            hit();
            return Ok(Some(e));
        }
        let rels = rel_key(base);
        let Some(store) = self.store.as_ref() else {
            return Ok(None);
        };
        let size = |e: &Entry| e.cards.iter().fold(1usize, |a, k| a.saturating_mul((*k).max(1)));
        let mut kept: Vec<(Vec<ColId>, Vec<u64>, Arc<Entry>)> = store
            .entries
            .under((agg, c), &rels, fps)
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
        let mut left: Vec<(Arc<Lut>, FKind)> = Vec::new();
        for (f, fp) in base.filters.iter().zip(fps) {
            if held.contains(fp) {
                continue;
            }
            let (FKind::Code(_) | FKind::Codes(_), [g]) = (&f.kind, f.cols.as_slice()) else {
                return Ok(None);
            };
            match self.group_lut(base, t, *g)? {
                Some(l) => left.push((l, f.kind.clone())),
                None => return Ok(None),
            }
        }
        let reads = |l: &Lut| luts.iter().any(|f| f.col == l.col);
        if !keys.iter().all(|(_, l)| reads(l)) || !left.iter().all(|(l, _)| reads(l)) {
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
            let codes = self.col(l.col)?.values.len();
            self.tick(codes)?;
            // (fewer groups than codes, the countries of the customers: each has its place, nothing to sort)
            let mut placed: Vec<Option<usize>> = vec![None; if fine_n <= codes { fine_n } else { 0 }];
            let mut add: Vec<(usize, usize)> = Vec::with_capacity(if placed.is_empty() { codes } else { 0 });
            for x in 0..codes {
                let (mut from, mut to) = (0usize, 0usize);
                for (f, place) in luts.iter().zip(&places).filter(|(f, _)| f.col == l.col) {
                    let Some(code) = f.code(x) else {
                        return Ok(None);
                    };
                    from = from.saturating_add(code.saturating_mul(*place));
                }
                for ((_, k), stride) in keys.iter().zip(&strides).filter(|((_, k), _)| k.col == l.col) {
                    let Some(code) = k.code(x) else {
                        return Ok(None);
                    };
                    to = to.saturating_add(code.saturating_mul(*stride));
                }
                for (f, kind) in left.iter().filter(|(f, _)| f.col == l.col) {
                    let Some(code) = f.code(x) else {
                        return Ok(None);
                    };
                    if !allows(kind, code) {
                        to = DROPPED;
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
        // (over DirectQuery tables a second evaluation may be a second statement)
        if self.store.is_none() || self.reads_a_source() {
            return Ok(());
        }
        let mut reads = Reads::default();
        for item in items {
            match item {
                CellItem::Expr(e) => self.reads_of(e, &mut reads, 0),
                CellItem::Measure(def) => {
                    if let Some(e) = &def.expr {
                        self.reads_of(e, &mut reads, 0);
                    }
                }
                CellItem::Agg(agg, c) => {
                    reads.plain.insert((agg, c));
                }
            }
        }
        reads.shifted.retain(|(a, _)| reads.plain.contains(a));
        let Some(cell) = combos.get(0).filter(|_| !reads.shifted.is_empty()) else {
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
        for (a, e) in &reads.shifted {
            // (its path asks for the same scan again, and finds it)
            if !matches!(self.read_period_first(*a, e, base, groups), Ok(true)) {
                let _ = self.scalar(e, &s);
            }
        }
        self.work = work;
        self.mem.refused = refused;
        Ok(())
    }

    /// Adds to `reads` the aggregations `e` reads, through its measures.
    fn reads_of(&mut self, e: &Expr, reads: &mut Reads, depth: usize) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        if let Some(a) = self.direct_agg(e, &Env::new(), 0) {
            reads.plain.insert(a);
            return;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Call { name, args, .. } => {
                let shifts = match name.to_ascii_uppercase().as_str() {
                    "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => true,
                    "CALCULATE" => args.iter().skip(1).flatten().any(|a| {
                        matches!(a, Expr::Call { name, .. } if takes_calendar(&name.to_ascii_uppercase()))
                    }),
                    _ => false,
                };
                if shifts && let Some(a) = arg(args, 0).and_then(|x| self.direct_agg(x, &Env::new(), 0)) {
                    if !reads.shifted.iter().any(|(b, _)| *b == a) {
                        reads.shifted.push((a, e.clone()));
                    }
                    return;
                }
                for a in args.iter().flatten() {
                    self.reads_of(a, reads, d);
                }
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let body = self
                    .measure_def(table.as_deref(), name)
                    .filter(|def| reads.seen.insert(def.name.to_lowercase()))
                    .and_then(|def| def.expr.clone());
                if let Some(body) = body {
                    self.reads_of(&body, reads, d);
                }
            }
            Expr::Unary { operand, .. } => self.reads_of(operand, reads, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.reads_of(lhs, reads, d);
                self.reads_of(rhs, reads, d);
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    self.reads_of(x, reads, d);
                }
            }
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    self.reads_of(&b.value, reads, d);
                }
                self.reads_of(body, reads, d);
            }
            _ => {}
        }
    }
}

/// The aggregations some expressions read.
#[derive(Default)]
struct Reads {
    /// In the cell's own filters.
    plain: HashSet<(Agg, ColId)>,
    /// Shifted in time, each with the first expression that does it.
    shifted: Vec<((Agg, ColId), Expr)>,
    /// The measures looked into.
    seen: HashSet<String>,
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
