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
//! Only exact states are folded (counts, whole numbers, Currency, first and last ranks): a sum of
//! doubles depends on the order of its additions.
//!
//! The scan by dates has to come first: [`Engine::read_dates_first`] sees to it where a sum is shown
//! beside its running total or its value a year before.

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::{Combos, MAX_EXPR_DEPTH, Scope, arg, calendar_ti::takes_calendar};
use super::cells::CellItem;
use super::{Acc, Agg, ColId, Engine, Entry, Env, FCtx, FKind, Fail, Lut, TabId, coarsen, rel_key};

/// A kept scan is folded when it has at most one group per this many rows of the table, and the
/// columns it groups through at most one code.
const ROWS_PER_GROUP: usize = 2;

/// Kept scans tried for one request.
const MAX_TRIED: usize = 4;

/// A fine group's rows are not in the result.
const DROPPED: usize = usize::MAX;

impl Lut {
    /// The grouping column's code of the rows whose code in [`Lut::col`] is `x`.
    fn code(&self, x: usize) -> Option<usize> {
        match &self.map {
            Some(m) => m.get(x).map(|c| *c as usize),
            None => Some(x),
        }
    }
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
        let rels = rel_key(base);
        let Some(store) = self.store.as_ref() else {
            return Ok(None);
        };
        let size = |e: &Entry| e.cards.iter().fold(1usize, |a, k| a.saturating_mul((*k).max(1)));
        let mut kept: Vec<(Vec<ColId>, Vec<u64>, Arc<Entry>)> = store
            .entries
            .iter()
            .filter(|(k, e)| {
                k.agg == agg
                    && k.col == c
                    && k.terms.is_empty()
                    && k.rels == rels
                    && !k.groups.is_empty()
                    && k.wanted.iter().all(|w| *w == 0)
                    && k.base.iter().all(|f| fps.contains(f))
                    && size(e).saturating_mul(ROWS_PER_GROUP) <= n
                    && matches!(
                        e.acc,
                        Acc::Rows(_) | Acc::Blanks(_) | Acc::Cur { .. } | Acc::Int { .. } | Acc::Ranks { .. }
                    )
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
        // the place of each key in a group's number (the last varies fastest)
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        let mut strides = vec![1usize; keys.len()];
        let mut coarse_n = 1usize;
        for (s, card) in strides.iter_mut().zip(&cards).rev() {
            *s = coarse_n;
            let Some(next) = coarse_n.checked_mul((*card).max(1)) else {
                return Ok(None);
            };
            coarse_n = next;
        }
        // what each code of each kept grouping column adds to the number, when its rows agree
        let mut adds: Vec<Vec<usize>> = Vec::with_capacity(luts.len());
        for (i, l) in luts.iter().enumerate() {
            // a column two kept groupings read is the first one's
            let first = luts.iter().position(|f| f.col == l.col) == Some(i);
            let codes = self.col(l.col)?.values.len();
            self.tick(codes)?;
            let mut add: Vec<Option<usize>> = vec![None; l.card.max(1)];
            if first {
                for x in 0..codes {
                    let mut to = 0usize;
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
                    match l.code(x).and_then(|g| add.get_mut(g)) {
                        Some(a @ None) => *a = Some(to),
                        Some(Some(a)) if *a == to => {}
                        _ => return Ok(None),
                    }
                }
            }
            // (a code no row can have adds nothing)
            adds.push(add.into_iter().map(|a| a.unwrap_or(0)).collect());
        }
        // the group of each kept group, their columns' numbers added
        let mut map = vec![0usize];
        for add in &adds {
            let mut next = Vec::with_capacity(map.len().saturating_mul(add.len()));
            for g in &map {
                next.extend(add.iter().map(|a| g.saturating_add(*a)));
            }
            map = next;
        }
        Ok(coarsen(&fine.acc, &map, coarse_n).map(|acc| Entry { cards, acc }))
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
        for (_, e) in &reads.shifted {
            let _ = self.scalar(e, &s);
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
