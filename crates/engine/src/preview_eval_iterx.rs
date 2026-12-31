//! Row iterators over a fact table as the items of a grouping (`docs/dev/engine.md`, "Expressions computed by
//! blocks"): `SUMMARIZECOLUMNS(D[g], "x", SUMX(T, T[a] * RELATED(P[b])))`, or a measure
//! whose expression is such an iterator, computed for every combination of the grouping at once
//! instead of once per cell.
//!
//! Each cell of the reference evaluates the iterator in its own filter context: the base filters
//! of the grouping plus one code of each grouping column. Its storage-engine path
//! ([`Engine::iterate_table_scan`]) already evaluates the body once per combination of the codes it
//! reads, so a cell costs one scan of the visible rows; a grouping of 1,000 products cost 1,000
//! scans. Here one grouped scan serves every cell. Its key is made of the grouping columns (their
//! lookup tables from the fact's columns, as the grouped aggregations use them) and of the columns
//! the body reads; parts that read the same fact column (`Produit[Produit]` and
//! `RELATED(Produit[PrixCatalogue])` both read `Ventes[ProduitKey]`) are fused into that column's
//! own codes when it has fewer codes than their product, so the key stays as small as the fact's
//! foreign keys and every part's code is a lookup from it, with no per-row hashing.
//!
//! - **Sums of exact products** (`preview_eval_linear.rs`): `SUMX`, `AVERAGEX` and `COUNTX` of
//!   products of columns of the table and `RELATED` columns holding whole numbers or Currency,
//!   added or subtracted: one grouped scan per product.
//! - **Any other row expression** ([`Engine::grouped_weighted`]): a tally of the rows and the
//!   first row of each (cell, body combination); the body evaluated once per combination met; each
//!   cell aggregates its combinations, weighted by their rows, in the order of their first rows,
//!   exactly as the per-cell path does it ([`Engine::weighted`]).
//! - **One that reads too many combinations of values, or has a `VAR`**: by blocks of rows
//!   ([`Engine::grouped_blocks`]).
//!
//! A `FILTER(T, p)` source whose predicate reads one column is judged once per code of it, as the
//! per-cell path does. Anything else, a relationship override (`USERELATIONSHIP`,
//! `CROSSFILTER`), a calculation group, an evaluation error, a key or a result too large, gives
//! `None` and the cells are evaluated one by one, which reports what the reference reports.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;

use super::super::super::dq::codes::Mix;
use super::super::super::limit;
use super::super::super::store::ColData;
use super::blocks::most_combos;
use super::linear::{column_of, terms_agg};
use super::numbered::{self, Numbered};
use super::{
    Acc, Agg, ColId, Combos, Engine, Env, FCtx, FKind, Fail, Filter, Lut, PredSet, Scope, TabId, V, internal,
    rel_key, trace,
};
use crate::preview::bound;

/// Most groups of the fused key of the tally ([`Engine::grouped_weighted`]).
const MAX_TALLY_GROUPS: usize = 1 << 22;

/// Most cells of a grouping computed at once (dense accumulators), whatever the rows of the table.
pub(super) const MAX_CELLS: usize = 1 << 22;

/// Rows a scan passes over in the time the evaluator takes for one combination of values, about.
const ROWS_PER_VALUE: usize = 64;

/// Most distinct counts added up for the cells of a grouping, one cell after the other.
const MAX_ADDED: usize = limit(1 << 18, 1 << 10);

/// Bytes an accumulator takes, about.
const CELL_BYTES: usize = 48;

/// Rows of a table for each value of a condition's column from which the values it keeps are a filter
/// ([`Engine::kept_column`]): fewer, and finding them costs what the rows do.
const ROWS_PER_KEPT: usize = limit(8, 2);

/// Most of these values: a bit for each fits in a core's second-level cache.
const MOST_KEPT: usize = 1 << 22;

/// A grouping part: the column it stands for (the scan cache's key) and the lookup table from a
/// column of the scanned table to its codes.
pub(super) type KPart = (ColId, Arc<Lut>);

/// The fused key of some parts: the key's parts, and for each input part the key part it reads
/// and the lookup from that part's codes to its own (`None`: the same codes).
pub(super) struct Fused {
    pub(super) keys: Vec<KPart>,
    of: Vec<(usize, Option<Arc<Lut>>)>,
}

impl Fused {
    /// The code of input part `i` in the key group whose part codes are `kc`.
    pub(super) fn code(&self, i: usize, kc: &[u32]) -> u32 {
        let Some((k, l)) = self.of.get(i) else {
            return 0;
        };
        let c = kc.get(*k).copied().unwrap_or(0);
        match l.as_ref().and_then(|l| l.map.as_ref()) {
            Some(m) => m.get(c as usize).copied().unwrap_or(0),
            None => c,
        }
    }

    /// Whether two groups of its key can have the same code of every input part: a column's own codes
    /// stand for parts that all look theirs up in them.
    fn repeats(&self) -> bool {
        (0..self.keys.len()).any(|k| {
            let own = |l: &Option<Arc<Lut>>| l.as_ref().is_some_and(|l| l.map.is_some());
            self.of.iter().filter(|(of, _)| *of == k).all(|(_, l)| own(l))
        })
    }

    /// The groups of its key.
    pub(super) fn groups(&self) -> Option<usize> {
        self.keys
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)))
    }
}

/// Rows of a cell with the same values of the columns the body reads.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Met {
    /// The cell, by the order it was met.
    slot: usize,
    /// The number of the values' combination.
    body: u32,
    first: u32,
    rows: u64,
}

/// The rows of one cell and one combination together, their first row the first of all; `slots`: each
/// cell and how many it has.
fn merge(met: &mut Vec<Met>, slots: &mut [(usize, usize)]) {
    // (by cell, then body, then first row: the order of its fields)
    scan::pool::sort(met);
    met.dedup_by(|m, kept| {
        let same = (m.slot, m.body) == (kept.slot, kept.body);
        if same {
            kept.rows = kept.rows.saturating_add(m.rows);
            if let Some((_, n)) = slots.get_mut(m.slot) {
                *n = n.saturating_sub(1);
            }
        }
        same
    });
}

/// `met` cell after cell (`slots`: how many each has), those of a cell in the order of their first
/// rows.
fn by_cell(met: Vec<Met>, slots: &[(usize, usize)]) -> Vec<Met> {
    let mut at: Vec<usize> = Vec::with_capacity(slots.len());
    let mut end = 0usize;
    for (_, n) in slots {
        at.push(end);
        end = end.saturating_add(*n);
    }
    let mut out = vec![Met::default(); met.len()];
    for m in met {
        if let Some(at) = at.get_mut(m.slot) {
            if let Some(o) = out.get_mut(*at) {
                *o = m;
            }
            *at = at.saturating_add(1);
        }
    }
    let mut cells = Vec::with_capacity(slots.len());
    let mut rest = out.as_mut_slice();
    for (_, n) in slots {
        let Some((own, others)) = std::mem::take(&mut rest).split_at_mut_checked(*n) else {
            break;
        };
        cells.push(own);
        rest = others;
    }
    scan::pool::each(cells, |_, own| own.sort_unstable_by_key(|m| m.first));
    out
}

/// The numbers of the combinations of codes a body reads, in the order they are met.
struct Bodies {
    cards: Vec<usize>,
    /// By the place of a combination in the product of the columns' codes: 0 none yet, else its
    /// number and one.
    dense: Vec<u32>,
    /// The same when that product is much larger than what can be met.
    sparse: HashMap<u128, u32, BuildHasherDefault<Mix>>,
}

impl Bodies {
    /// Of columns of `cards` codes, at most `most` combinations.
    fn new(cards: &[usize], most: usize) -> Bodies {
        let all = cards.iter().try_fold(1usize, |a, c| a.checked_mul((*c).max(1)));
        let dense = all.filter(|a| *a <= most.saturating_mul(4)).unwrap_or(0);
        Bodies {
            cards: cards.to_vec(),
            dense: vec![0; dense],
            sparse: HashMap::default(),
        }
    }

    /// The number of the combination `codes`, `next` the first time; `None`: a code past its
    /// column's.
    fn number(&mut self, codes: impl Iterator<Item = u32>, next: usize) -> Option<u32> {
        let next = u32::try_from(next).ok()?;
        let mut at = 0u128;
        for (c, card) in codes.zip(&self.cards) {
            let (c, card) = (c as usize, (*card).max(1));
            if c >= card {
                return None;
            }
            at = at.checked_mul(card as u128)?.checked_add(c as u128)?;
        }
        if self.dense.is_empty() {
            return Some(*self.sparse.entry(at).or_insert(next));
        }
        let n = self.dense.get_mut(usize::try_from(at).ok()?)?;
        if *n == 0 {
            *n = next.checked_add(1)?;
        }
        n.checked_sub(1)
    }
}

/// The part codes of group `g` of a key of `cards` codes per part, the first part slowest.
pub(super) fn decode(cards: &[usize], mut g: usize, out: &mut [u32]) {
    for (o, card) in out.iter_mut().zip(cards).rev() {
        let card = (*card).max(1);
        *o = u32::try_from(g % card).unwrap_or(u32::MAX);
        g /= card;
    }
}

/// How the cells of a grouping map to dense numbers: the grouping columns that reach the table,
/// their position among the grouping's columns, and their codes.
pub(super) struct Cells {
    pos: Vec<usize>,
    cards: Vec<usize>,
    /// How the cells are numbered, when they are not every combination of the columns' codes: the
    /// cell parts are then its keys, and `cards` their codes.
    by: Option<Arc<Numbered>>,
}

impl Cells {
    /// The cell of a combination of the grouping (`None`: a code none of the rows can have).
    pub(super) fn of_combo(&self, combo: &[u32]) -> Option<usize> {
        if let Some(by) = &self.by {
            return by.group(|k| combo.get(*self.pos.get(k)?).copied());
        }
        let mut id = 0usize;
        for (p, card) in self.pos.iter().zip(&self.cards) {
            let c = *combo.get(*p)? as usize;
            if c >= (*card).max(1) {
                return None;
            }
            id = id.checked_mul((*card).max(1))?.checked_add(c)?;
        }
        Some(id)
    }

    /// The cell of the cell parts' codes `codes` (in the order of `pos`).
    fn of_codes(&self, codes: impl Iterator<Item = u32>) -> Option<usize> {
        let mut id = 0usize;
        for (c, card) in codes.zip(&self.cards) {
            let c = c as usize;
            if c >= (*card).max(1) {
                return None;
            }
            id = id.checked_mul((*card).max(1))?.checked_add(c)?;
        }
        Some(id)
    }
}

/// The rows an iterator adds: those of table `t` (of `n` rows) that the filters `base` show, and
/// whose code of a column passes the `FILTER` predicate.
pub(super) struct Kept {
    pub(super) t: TabId,
    pub(super) n: usize,
    pub(super) base: Vec<Filter>,
    pub(super) keep: Option<(ColId, Arc<Vec<bool>>)>,
}

impl Kept {
    /// Its filters, the predicate's codes as one of them.
    pub(super) fn filters(&self) -> Vec<Filter> {
        let mut out = self.base.clone();
        if let Some((c, codes)) = &self.keep {
            out.push(Filter {
                table: self.t,
                cols: Arc::new(vec![*c]),
                kind: FKind::Codes(Arc::clone(codes)),
            });
        }
        out
    }

    /// The filter context they are the visible rows of, in the relationship state of `fc`.
    pub(super) fn context(&self, fc: &FCtx) -> FCtx {
        FCtx {
            filters: self.filters(),
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        }
    }
}

/// What both paths share: the iterated table's rows and the cells.
pub(super) struct Setup {
    pub(super) cells: Cells,
    pub(super) cell_parts: Vec<KPart>,
    pub(super) rows: Kept,
}

impl Engine<'_, '_> {
    /// The values of the item `e` of a grouping by `groups` in `fc` for each of `combos`, when it
    /// is a row iterator over a model table (inline, or a measure whose expression is one) that
    /// one grouped scan computes for every cell; `None`: the cells are evaluated one by one.
    pub(in crate::preview::general) fn vector_iter(
        &mut self,
        e: &Expr,
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
        depth: usize,
    ) -> Result<Option<Vec<V>>, Fail> {
        if off() || self.store.is_none() || !self.groups.is_empty() || depth > 16 || !rel_key(fc).is_empty() {
            return Ok(None);
        }
        match e {
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let Some(def) = self.measure_def(table.as_deref(), name) else {
                    return Ok(None);
                };
                let Some(body) = def.expr.as_ref() else {
                    return Ok(None);
                };
                // a measure's expression sees no variable of the query
                let env = Env::new();
                let inner = Scope { env: &env, ..*s };
                self.vector_iter(body, &inner, fc, groups, combos, depth.saturating_add(1))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => {
                // `CALCULATE(x, T[c] > 4, …)` with filters on tables no grouping column belongs
                // to: a boolean filter replaces the filters on its column (and, on a date table's
                // key, on its table), never a cell's, so the context of each cell is the
                // grouping's context with the filters applied, plus the cell's codes
                let Some(Some(inner)) = args.first() else {
                    return Ok(None);
                };
                for a in args.iter().skip(1) {
                    let Some(a) = a else {
                        return Ok(None);
                    };
                    if !self.simple_filter_outside(a, groups)? {
                        return Ok(None);
                    }
                }
                let sc = Scope { fc, rc: &[], ..*s };
                let Ok(fc2) = self.calc_ctx(args, &sc) else {
                    return Ok(None);
                };
                self.vector_iter(inner, s, &fc2, groups, combos, depth.saturating_add(1))
            }
            Expr::Call { name, args, .. } => {
                let f = name.to_ascii_uppercase();
                if f == "RANKX" {
                    return self.vector_rank(args, s, fc, groups, combos);
                }
                let listed = match f.as_str() {
                    "COUNTROWS" | "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                        self.listed_args(&f, args, s)
                    }
                    _ => None,
                };
                let (env, args) = match &listed {
                    Some((env, args)) => (env, args),
                    None => (s.env, args),
                };
                let s = &Scope { env, ..*s };
                if let ("COUNTROWS", [Some(src)]) = (f.as_str(), args.as_slice()) {
                    if let Some((t, cols)) = self.summarized(src, s)? {
                        if let Expr::Call { args, .. } = src
                            && let Some(v) = self.count_in_each(args, &cols, s, fc, groups, combos)?
                        {
                            return Ok(Some(v));
                        }
                        return self.count_combinations(t, &cols, fc, groups, combos);
                    }
                    let Some((_, t, kept)) = self.kept_in_each_cell(src, s, fc)? else {
                        return Ok(None);
                    };
                    return match self.counted_col(t) {
                        Some(c) => self.vector_agg(Agg::CountRows, c, &kept, groups, combos),
                        None => Ok(None),
                    };
                }
                if !matches!(
                    f.as_str(),
                    "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX"
                ) {
                    return Ok(None);
                }
                let [Some(src), Some(body)] = args.as_slice() else {
                    return Ok(None);
                };
                self.iterator_cells_shared(&f, (src, body), (s, fc), groups, combos)
            }
            _ => Ok(None),
        }
    }

    /// The iterator `f` of the row expression `body` over `src`, the rows of a model table, for each of
    /// `combos` in `fc`; `None`: the cells are evaluated one by one.
    pub(super) fn iterator_cells(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        // (a condition on many values: with the rows, not first once for each)
        let inner = Scope { fc, rc: &[], ..*s };
        if self.many_judged(src, body, &inner)? {
            if let Some(v) = self.kept_column(f, (src, body), (s, fc), groups, combos)? {
                return Ok(Some(v));
            }
            if let Some(v) = self.grouped_blocks(f, (src, body), s, fc, groups, combos)? {
                return Ok(Some(v));
            }
        }
        if let Some(setup) = self.iter_setup(src, body, s, fc, groups)? {
            return self.grouped_rows(f, (src, body), (s, fc, groups), &setup, combos);
        }
        if let Some(v) = self.fanned_terms(f, (src, body), (s, fc, groups), combos)? {
            return Ok(Some(v));
        }
        if let Some(v) = self.fanned_totals(f, (src, body), (s, fc, groups), combos)? {
            return Ok(Some(v));
        }
        // a condition on several columns: the rows it keeps as filters, for a body that reads the row alone
        // (`FILTER` changes no filter context: `MAX(T[c])` in the body reads the rows of the cell)
        if let Some((name, t, kept)) = self.kept_in_each_cell(src, s, fc)?
            && self.cond_deps(body, t, &Scope { fc, ..*s }, &mut Vec::new(), &mut Vec::new(), 0)?
                == Some(false)
        {
            let inner = Scope { fc: &kept, ..*s };
            let at = (&inner, &kept, groups);
            if let Some(setup) = self.iter_setup(name, body, &inner, &kept, groups)? {
                return self.grouped_rows(f, (name, body), at, &setup, combos);
            }
            return self.grouped_blocks(f, (name, body), &inner, &kept, groups, combos);
        }
        self.grouped_blocks(f, (src, body), s, fc, groups, combos)
    }

    /// `f(FILTER(T, p), T[c])` for every cell, when `p` reads one column of far fewer values than `T` has rows:
    /// the aggregation of `c` in the rows that hold the values `p` keeps, a filter of its scan. Those are found by
    /// blocks and looked up in a table of bits that a core's cache holds, where vectors compute `p` in every row.
    /// `None`: another shape.
    fn kept_column(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc): (&Scope, &FCtx),
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Expr::Call { args, .. } = src else {
            return Ok(None);
        };
        let [Some(Expr::Name { name, .. }), Some(p)] = args.as_slice() else {
            return Ok(None);
        };
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let Some(agg) = self.column_body(f, body, t)? else {
            return Ok(None);
        };
        let (mut of, mut read) = (Vec::new(), Vec::new());
        if !self.row_deps(fc, p, t, s.env, &mut of, 0)? || !self.row_deps(fc, body, t, s.env, &mut read, 0)? {
            return Ok(None);
        }
        let ([of], [c]) = (of.as_slice(), read.as_slice()) else {
            return Ok(None);
        };
        if self.col_table(*of)? != t
            || self.col(*of)?.values.len() > self.rows(t)? / ROWS_PER_KEPT
            || self.col(*of)?.values.len() > MOST_KEPT
        {
            return Ok(None);
        }
        let Some((_, _, kept)) = self.kept_in_each_cell(src, s, fc)? else {
            return Ok(None);
        };
        let made = self.vector_agg(agg, *c, &kept, groups, combos)?;
        #[cfg(test)]
        if made.is_some() {
            KEPT_COLUMNS.with(|n| n.set(n.get().saturating_add(1)));
        }
        Ok(made)
    }

    /// `f(src, body)` for every cell from the rows `st` finds: sums of exact products, the body in the rows, or
    /// once per combination of the values it reads.
    fn grouped_rows(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc, groups): (&Scope, &FCtx, &[ColId]),
        st: &Setup,
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let agg = terms_agg(f);
        // (exact products by a key of many groups cost more than the rows on vectors)
        let scope = Scope { fc, rc: &[], ..*s };
        // (and need codes, that a column just imported may do without)
        let rows_first = agg.is_some()
            && (self.reads_rows_as_kept(body, st.rows.t, &scope)?
                || self.many_term_groups(body, st.rows.t, (s, fc), &st.cell_parts)?)
            && self.on_vectors(body, st.rows.t, &scope)?;
        if let Some(agg) = agg.filter(|_| !rows_first)
            && let Some(v) = self.grouped_terms((agg, true), body, s, fc, st, combos)?
        {
            return Ok(Some(v));
        }
        if let Some(v) = self.grouped_blocks(f, (src, body), s, fc, groups, combos)? {
            return Ok(Some(v));
        }
        if let Some(agg) = agg
            && let Some(v) = self.grouped_terms((agg, false), body, s, fc, st, combos)?
        {
            return Ok(Some(v));
        }
        self.grouped_weighted(f, (src, body), s, fc, st, combos)
    }

    /// The model table `e` groups by its columns or related ones alone (`SUMMARIZE(T, D[c], …)`),
    /// each of whose codes is a value of its own.
    pub(in crate::preview::general) fn summarized(
        &mut self,
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<(TabId, Vec<ColId>)>, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        let [Some(Expr::Name { name: table, .. }), by @ ..] = args.as_slice() else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case("SUMMARIZE")
            || by.is_empty()
            || s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(table))
        {
            return Ok(None);
        }
        let Some(t) = self.table_id(table) else {
            return Ok(None);
        };
        // (its blank row is in no group here)
        if self.has_blank_row(t)? || self.tabs.iter().any(|x| x.hidden_blank) {
            return Ok(None);
        }
        let mut cols = Vec::with_capacity(by.len());
        for c in by {
            let Some(Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            }) = c
            else {
                return Ok(None);
            };
            if self.measure_def(Some(tn), name).is_some() {
                return Ok(None);
            }
            match self.col_id(tn, name) {
                Some(c) if !cols.contains(&c) && self.own_keys(c)? => cols.push(c),
                _ => return Ok(None),
            }
        }
        Ok(Some((t, cols)))
    }

    /// [`Engine::count_combinations`] of `SUMMARIZE(args)` for few cells, one after the other: the
    /// distinct counts they add up are one scan for all of them (`preview_eval_combined.rs`), of fewer
    /// groups than one of every column. `None`: too many groups to add, or not counted so.
    fn count_in_each(
        &mut self,
        args: &[Option<Expr>],
        cols: &[ColId],
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let (mut others, mut most) = (combos.len(), 1usize);
        for c in cols {
            let n = self.col(*c)?.values.len().max(1);
            others = others.saturating_mul(n.min(most));
            most = most.max(n);
        }
        if others > MAX_ADDED {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            let mut own = fc.child();
            for (c, code) in groups.iter().zip(combo) {
                let f = self.codes_filter(*c, &[*code])?;
                own.filters.push(f);
            }
            let cell = Scope {
                fc: &own,
                rc: &[],
                ..*s
            };
            match self.count_summarized(args, &cell)? {
                Some(v) => out.push(v),
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    /// [`Engine::count_combinations`] by the combinations of each cell alone
    /// ([`Engine::combinations`]); `None`: they are too many to number.
    fn combinations_in_cells(
        &mut self,
        st: &Setup,
        cols: &[ColId],
        reach: &[bool],
        fc: &FCtx,
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let t = st.rows.t;
        if st.cells.by.is_some() || st.cell_parts.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        let mut read: Vec<KPart> = Vec::with_capacity(cols.len());
        for c in cols {
            // (a related column is read by the relationship its filters come through)
            if !reach.get(self.col_table(*c)?).copied().unwrap_or(false) {
                return Ok(None);
            }
            match self.group_lut(fc, t, *c)? {
                Some(l) => read.push((*c, l)),
                None => return Ok(None),
            }
        }
        let base = st.rows.filters();
        let Some(entry) = self.combinations(&read, (t, st.rows.n), fc, base, &st.cell_parts)? else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            let n = match st.cells.of_combo(combo) {
                Some(g) => super::combined::counted(&entry, g),
                None => Some(0),
            };
            match n {
                None => return Ok(None),
                Some(0) => out.push(V::Blank),
                Some(n) => out.push(V::Num(n as f64)),
            }
        }
        self.tick(combos.len())?;
        super::combined::hit();
        Ok(Some(out))
    }

    /// How many combinations of the values of `cols` the rows of `t` visible in each cell hold: one
    /// count of the rows by the cells' codes and those tells every cell.
    fn count_combinations(
        &mut self,
        t: TabId,
        cols: &[ColId],
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(st) = self.cells_over(t, fc, groups)? else {
            return Ok(None);
        };
        let reach = self.reach(fc, t)?;
        if let Some(v) = self.combinations_in_cells(&st, cols, &reach, fc, combos)? {
            return Ok(Some(v));
        }
        let mut keys: Vec<KPart> = Vec::with_capacity(groups.len().saturating_add(cols.len()));
        for g in st.cells.pos.iter().filter_map(|p| groups.get(*p)).chain(cols) {
            // (a related column is read by the relationship its filters come through)
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(false) {
                return Ok(None);
            }
            match self.group_lut(fc, t, *g)? {
                Some(l) => keys.push((*g, l)),
                None => return Ok(None),
            }
        }
        let Some(any) = self.counted_col(t) else {
            return Ok(None);
        };
        let d = self.col(any)?;
        let base = st.rows.filters();
        let Some(held) = self.entry(Agg::CountRows, any, &d, t, st.rows.n, fc, base, &keys)? else {
            return Ok(None);
        };
        let Acc::Rows(rows) = &held.acc else {
            return Ok(None);
        };
        self.tick(rows.len())?;
        let cells = numbered::product(&st.cells.cards).unwrap_or(0);
        let mut counts = vec![0u64; cells];
        let mut codes = vec![0u32; held.columns()];
        let mut cell = vec![0u32; groups.len()];
        let mut w = numbered::Work::default();
        for (g, _) in rows.iter().enumerate().filter(|(_, n)| **n > 0) {
            held.codes(g, &mut w, &mut codes);
            for (p, c) in st.cells.pos.iter().zip(&codes) {
                if let Some(slot) = cell.get_mut(*p) {
                    *slot = *c;
                }
            }
            if let Some(k) = st.cells.of_combo(&cell).and_then(|c| counts.get_mut(c)) {
                *k = k.saturating_add(1);
            }
        }
        self.tick(combos.len())?;
        let of = |combo: &[u32]| st.cells.of_combo(combo).and_then(|c| counts.get(c).copied());
        let out = combos.iter().map(|combo| match of(combo) {
            None | Some(0) => V::Blank,
            Some(k) => V::Num(k as f64),
        });
        super::combined::hit();
        Ok(Some(out.collect()))
    }

    /// Whether `a` is a boolean filter `T[c] op constant` (or `constant op T[c]`) on a column of
    /// a table that holds none of `groups`.
    fn simple_filter_outside(&mut self, a: &Expr, groups: &[ColId]) -> Result<bool, Fail> {
        let Expr::Binary { op, lhs, rhs, .. } = a else {
            return Ok(false);
        };
        if !matches!(op.as_str(), "=" | "==" | "<>" | "<" | "<=" | ">" | ">=") {
            return Ok(false);
        }
        let constant = |e: &Expr| match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Unary { op, operand, .. } => op == "-" && matches!(**operand, Expr::Number { .. }),
            _ => false,
        };
        let col = match (&**lhs, &**rhs) {
            (c @ Expr::Column { .. }, k) if constant(k) => c,
            (k, c @ Expr::Column { .. }) if constant(k) => c,
            _ => return Ok(false),
        };
        let Expr::Column {
            table: Some(tn),
            name,
            variation: None,
            ..
        } = col
        else {
            return Ok(false);
        };
        if self.measure_def(Some(tn), name).is_some() {
            return Ok(false);
        }
        let Some(c) = self.col_id(tn, name) else {
            return Ok(false);
        };
        let ct = self.col_table(c)?;
        for g in groups {
            if self.col_table(*g)? == ct {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The table `src` iterates (`T` or `FILTER(T, p)`, `p` reading one column of `T`), when
    /// `body` reads only its columns and `RELATED` columns, with the cells of the grouping.
    pub(super) fn iter_setup(
        &mut self,
        src: &Expr,
        body: &Expr,
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<Setup>, Fail> {
        let (name, pred) = match src {
            Expr::Name { name, .. } => (name, None),
            Expr::Call {
                name: fname, args, ..
            } if fname.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(p)] => (name, Some(p)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let Some(mut st) = self.cells_over(t, fc, groups)? else {
            return Ok(None);
        };
        st.rows.keep = match pred {
            None => None,
            Some(pe) => {
                let mut pdeps = Vec::new();
                if !self.row_deps(s.fc, pe, t, s.env, &mut pdeps, 0)? {
                    return Ok(None);
                }
                let [pc] = pdeps.as_slice() else {
                    return Ok(None);
                };
                let Some(keep) = self.keep_codes(pe, t, *pc, s, fc)? else {
                    return Ok(None);
                };
                Some((*pc, Arc::new(keep)))
            }
        };
        Ok(Some(st))
    }

    /// The rows of `t` in `fc` and the cells of the grouping `groups` they fall in; `None`: too
    /// many, or a grouping column that is not a function of a column of `t`.
    pub(super) fn cells_over(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<Setup>, Fail> {
        let n = self.rows(t)?;
        let reach = self.reach(fc, t)?;
        let mut cell_parts = Vec::new();
        let mut pos = Vec::new();
        for (gi, g) in groups.iter().enumerate() {
            // a filter that does not reach the table changes nothing in it
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(None);
            };
            cell_parts.push((*g, l));
            pos.push(gi);
        }
        let base: Vec<Filter> = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true))
            .cloned()
            .collect();
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        // (far more cells than rows: those the rows fall in)
        let mut by = None;
        let cards = |parts: &[KPart]| parts.iter().map(|(_, l)| l.card).collect::<Vec<usize>>();
        if numbered::product(&cards(&cell_parts)).is_none_or(|c| c > n) {
            let p = self.pred(&base_fc, t)?;
            if let Some((own, numbers)) =
                self.numbered((t, n), &base_fc, p.as_ref(), &cell_parts, (CELL_BYTES, false))?
            {
                cell_parts = own;
                by = Some(numbers);
            }
        }
        let base = base_fc.filters;
        let cards = cards(&cell_parts);
        if numbered::product(&cards).is_none_or(|c| c > bound(MAX_CELLS.max(n), 8)) {
            return Ok(None);
        }
        Ok(Some(Setup {
            cells: Cells { pos, cards, by },
            cell_parts,
            rows: Kept {
                t,
                n,
                base,
                keep: None,
            },
        }))
    }

    /// The codes of column `c` of `t` whose value passes the row predicate `pe`, judged on the
    /// first row of each code (the predicate reads only that column): what the per-cell path
    /// keeps. `None` on any error (the cells then report it, or not, as before).
    pub(super) fn keep_codes(
        &mut self,
        pe: &Expr,
        t: TabId,
        c: ColId,
        s: &Scope,
        fc: &FCtx,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let d = self.col(c)?;
        let Some(first) = d.first_rows() else {
            return Ok(None);
        };
        let mut reps: Vec<(u32, u32)> = first
            .iter()
            .enumerate()
            .filter(|(_, r)| **r != u32::MAX)
            .filter_map(|(g, r)| u32::try_from(g).ok().map(|g| (*r, g)))
            .collect();
        reps.sort_unstable();
        let rows: Vec<u32> = reps.iter().map(|(r, _)| *r).collect();
        let inner = Scope { fc, rc: &[], ..*s };
        let Ok(vals) = self.values_there(t, rows, pe, &inner) else {
            return Ok(None);
        };
        let mut keep = vec![false; d.values.len()];
        for ((_, code), v) in reps.iter().zip(&vals) {
            match (keep.get_mut(*code as usize), super::super::truth(v)) {
                (Some(k), Ok(b)) => *k = b,
                _ => return Ok(None),
            }
        }
        Ok(Some(keep))
    }

    /// Fuses parts that read the same column of the scanned table `t` into that column's own
    /// codes when it has fewer codes than their product (see the module's notes).
    pub(super) fn fuse(&mut self, fc: &FCtx, t: TabId, parts: &[KPart]) -> Result<Option<Fused>, Fail> {
        let mut keys: Vec<KPart> = Vec::new();
        let mut of: Vec<(usize, Option<Arc<Lut>>)> = vec![(0, None); parts.len()];
        let mut done = vec![false; parts.len()];
        for i in 0..parts.len() {
            if done.get(i).copied().unwrap_or(true) {
                continue;
            }
            let Some((_, li)) = parts.get(i) else {
                return Ok(None);
            };
            let src = li.col;
            // the distinct parts (by lookup table) over the same column
            let mut members: Vec<usize> = Vec::new();
            let mut distinct: Vec<Arc<Lut>> = Vec::new();
            for (j, (_, lj)) in parts.iter().enumerate().skip(i) {
                // (numbers of rows are no lookup from a column)
                let same = j == i || (lj.col == src && lj.ids.is_none() && li.ids.is_none());
                if same && !done.get(j).copied().unwrap_or(true) {
                    members.push(j);
                    if !distinct.iter().any(|l| Arc::ptr_eq(l, lj)) {
                        distinct.push(Arc::clone(lj));
                    }
                }
            }
            for j in &members {
                if let Some(d) = done.get_mut(*j) {
                    *d = true;
                }
            }
            let identity = distinct.iter().any(|l| l.map.is_none() && l.ids.is_none());
            let product = distinct
                .iter()
                .try_fold(1usize, |a, l| a.checked_mul(l.card.max(1)));
            let src_card = self.col(src)?.values.len();
            if distinct.len() > 1 && (identity || product.is_none_or(|p| src_card <= p)) {
                // the column's own codes: every part a lookup from them
                let Some(own) = self.group_lut(fc, t, src)? else {
                    return Ok(None);
                };
                if own.map.is_some() {
                    return Ok(None);
                }
                let k = keys.len();
                keys.push((src, own));
                for j in members {
                    let lj = parts.get(j).map(|(_, l)| Arc::clone(l));
                    if let Some(o) = of.get_mut(j) {
                        *o = (k, lj.filter(|l| l.map.is_some()));
                    }
                }
            } else {
                // each distinct part its own key part
                for l in distinct {
                    let k = keys.len();
                    let g = members
                        .iter()
                        .find_map(|j| {
                            parts
                                .get(*j)
                                .filter(|(_, lj)| Arc::ptr_eq(lj, &l))
                                .map(|(g, _)| *g)
                        })
                        .unwrap_or(src);
                    keys.push((g, Arc::clone(&l)));
                    for j in &members {
                        if parts.get(*j).is_some_and(|(_, lj)| Arc::ptr_eq(lj, &l))
                            && let Some(o) = of.get_mut(*j)
                        {
                            *o = (k, None);
                        }
                    }
                }
            }
        }
        Ok(Some(Fused { keys, of }))
    }

    /// `SUMX` / `AVERAGEX` / `COUNTX` of a sum of exact products for every cell
    /// (`preview_eval_linear.rs`); `None`: another path. `few`: only when their scans have few groups
    /// beside the rows, which are otherwise read by blocks for less.
    fn grouped_terms(
        &mut self,
        (agg, few): (Agg, bool),
        body: &Expr,
        s: &Scope,
        fc: &FCtx,
        st: &Setup,
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(terms) = self.linear_terms(body, st.rows.t, s, fc, 0)? else {
            return Ok(None);
        };
        let Some(c) = column_of(&terms) else {
            return Ok(None);
        };
        if few && !self.terms_are_few(&terms, st.rows.t, fc, &st.cell_parts, st.rows.n)? {
            return Ok(None);
        }
        let Some(e) = self.terms_entry(agg, &terms, &st.rows, fc, &st.cell_parts)? else {
            return Ok(None);
        };
        let d = self.col(c)?;
        self.tick(combos.len())?;
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            out.push(match st.cells.of_combo(combo) {
                Some(cell) => self.value_of(agg, c, &d, &e, cell)?,
                None => V::Blank,
            });
        }
        hit(0);
        Ok(Some(out))
    }

    /// Any row iterator for every cell: one tally of the rows by (cell, combination of the codes
    /// the body reads), the body once per combination, each cell's combinations aggregated in
    /// the order of their first rows (see the module's notes); `None`: the cells one by one.
    fn grouped_weighted(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        s: &Scope,
        fc: &FCtx,
        st: &Setup,
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let t = st.rows.t;
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let body_parts = self.body_parts(fc, t, body, s.env, &deps)?;
        let mut parts: Vec<KPart> = st.cell_parts.clone();
        for (c, _, l) in &body_parts {
            let l = match l {
                Some(l) => Arc::clone(l),
                None => match self.group_lut(fc, t, *c)? {
                    Some(l) if l.map.is_none() => l,
                    _ => return Ok(None),
                },
            };
            parts.push((*c, l));
        }
        let Some(fused) = self.fuse(fc, t, &parts)? else {
            return Ok(None);
        };
        let mut datas: Vec<Arc<ColData>> = Vec::with_capacity(fused.keys.len());
        for (_, l) in &fused.keys {
            datas.push(self.col(l.col)?);
        }
        let n = st.rows.n;
        let ctx = st.rows.context(fc);
        let p = self.pred(&ctx, t)?.unwrap_or_else(|| PredSet::all(n));
        self.tick_scan(n)?;
        let cards: Vec<usize> = fused.keys.iter().map(|(_, l)| l.card).collect();
        let many = numbered::product(&cards).is_none_or(|g| g > tally_groups());
        let by = match self.numbered((t, n), &ctx, Some(&p), &fused.keys, (12, many))? {
            // (nearly one combination a row, for few cells: each reads its rows at less cost)
            Some((_, by))
                if by.groups() > most_combos(n)
                    && combos.len().saturating_mul(n) <= by.groups().saturating_mul(ROWS_PER_VALUE) =>
            {
                return Ok(None);
            }
            Some((own, by)) => {
                datas.clear();
                #[cfg(test)]
                if many {
                    FEW.with(|f| f.set((f.get().0, f.get().1 + 1)));
                }
                for (_, l) in &own {
                    datas.push(self.col(l.col)?);
                }
                Some((own, by))
            }
            None if many => return Ok(None),
            None => None,
        };
        let tally = {
            let keys = by.as_ref().map_or(&fused.keys, |(own, _)| own);
            let key_parts: Vec<scan::KeyPart<'_>> =
                keys.iter().zip(&datas).map(|((_, l), d)| l.part(d)).collect();
            let Some(key) = scan::Key::new(key_parts) else {
                return Ok(None);
            };
            let sel = p.selection();
            let (rows, g) = (sel.rows, key.groups());
            let (_states, routed) =
                self.grouped_scan_charge("a tally of cells and combinations", rows, g, 12)?;
            if self.tracing() {
                let cells: Vec<ColId> = st.cell_parts.iter().map(|(c, _)| *c).collect();
                self.trace_begin(trace::Kind::Iterate, t, &deps, &cells, &ctx.filters);
                self.trace_scanned(n);
            }
            let tally = scan::scan_groups_within(&sel, &key, None, 12, routed, scan::Tally::new);
            self.trace_tally(tally.as_ref());
            let Some(tally) = tally else {
                return internal();
            };
            tally
        };
        self.tick(tally.counts.len())?;
        // (cell, body combination) of each key group met: the first row and the rows of each
        let ncell_parts = st.cell_parts.len();
        let body_cards: Vec<usize> = parts.iter().skip(ncell_parts).map(|(_, l)| l.card).collect();
        let mut bodies = Bodies::new(&body_cards, tally.counts.len());
        let mut combo_first: Vec<u32> = Vec::new();
        let mut slot_of: HashMap<usize, usize, BuildHasherDefault<Mix>> = HashMap::default();
        let mut slots: Vec<(usize, usize)> = Vec::new();
        // (as many as groups with rows, twice: in the order of the groups, then of the cells)
        let some = tally.counts.iter().filter(|rows| **rows > 0).count();
        let _met = self.charge_bytes(
            &|| format!("the {some} combinations of a row expression"),
            some.saturating_mul(2).saturating_mul(size_of::<Met>()),
        )?;
        let mut met: Vec<Met> = Vec::with_capacity(some);
        let mut kc = vec![0u32; cards.len()];
        let mut w = numbered::Work::default();
        for (g, (rows, first)) in tally.counts.iter().zip(&tally.first).enumerate() {
            if *rows == 0 || *first == u32::MAX {
                continue;
            }
            match &by {
                Some((_, by)) => by.codes(g, &mut w, &mut kc),
                None => decode(&cards, g, &mut kc),
            }
            let Some(cell) = st.cells.of_codes((0..ncell_parts).map(|i| fused.code(i, &kc))) else {
                continue;
            };
            let codes = (0..body_cards.len()).map(|i| fused.code(ncell_parts.saturating_add(i), &kc));
            let Some(body) = bodies.number(codes, combo_first.len()) else {
                return Ok(None);
            };
            match combo_first.get_mut(body as usize) {
                Some(f0) => *f0 = (*f0).min(*first),
                None => combo_first.push(*first),
            }
            let next = slots.len();
            let slot = *slot_of.entry(cell).or_insert(next);
            match slots.get_mut(slot) {
                Some((_, n)) => *n = n.saturating_add(1),
                None => slots.push((cell, 1)),
            }
            met.push(Met {
                slot,
                body,
                first: *first,
                rows: *rows,
            });
        }
        drop((tally, bodies, slot_of));
        if fused.repeats() {
            merge(&mut met, &mut slots);
        }
        // the body once per combination, on its first row (it reads only the combination's
        // values); an error: the cells one by one, which report it as before
        let inner = Scope { fc, rc: &[], ..*s };
        let Ok(vals) = self.values_there(t, combo_first, body, &inner) else {
            return Ok(None);
        };
        // each cell's combinations in the order of their first rows
        let mut cell_vals: HashMap<usize, V> = HashMap::with_capacity(slots.len());
        let sorted = by_cell(met, &slots);
        let mut rest = sorted.as_slice();
        for (cell, n) in slots {
            let Some((own, others)) = rest.split_at_checked(n) else {
                return internal();
            };
            rest = others;
            let mut vs: Vec<(V, u64)> = Vec::with_capacity(n);
            for m in own {
                match vals.get(m.body as usize) {
                    Some(v) => vs.push((v.clone(), m.rows)),
                    None => return internal(),
                }
            }
            // an error (a text summed): the cells one by one, which report the reference's first
            let Ok(v) = self.weighted(f, vs, (src, body), s.env) else {
                return Ok(None);
            };
            cell_vals.insert(cell, v);
        }
        self.tick(combos.len())?;
        let out = combos
            .iter()
            .map(|combo| {
                st.cells
                    .of_combo(combo)
                    .and_then(|c| cell_vals.get(&c).cloned())
                    .unwrap_or(V::Blank)
            })
            .collect();
        hit(1);
        Ok(Some(out))
    }
}

#[cfg(test)]
thread_local! {
    /// Results of [`Engine::kept_column`], for the tests.
    static KEPT_COLUMNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Results given by (sums of exact products, weighted combinations, sums of exact products
    /// for one cell), for the tests.
    static HITS: std::cell::Cell<(usize, usize, usize)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// Aggregations of a column in the rows a condition on another keeps, read as a filter, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn kept_columns() -> usize {
    KEPT_COLUMNS.with(std::cell::Cell::get)
}

/// One more result of the sums of products (`0`), weighted (`1`) or one cell's sums of products
/// (`2`) path.
#[cfg(test)]
pub(super) fn hit(path: usize) {
    HITS.with(|h| {
        let (a, b, c) = h.get();
        h.set(match path {
            0 => (a + 1, b, c),
            1 => (a, b + 1, c),
            _ => (a, b, c + 1),
        });
    });
}

#[cfg(not(test))]
pub(super) fn hit(_path: usize) {}

/// Results given so far on this thread by (sums of exact products, weighted combinations, sums
/// of exact products for one cell).
#[cfg(test)]
pub(in crate::preview::general) fn iterx_hits() -> (usize, usize, usize) {
    HITS.with(|h| h.get())
}

#[cfg(test)]
thread_local! {
    /// The path turned off (the cells one by one), for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_iterx_off(off: bool) {
    OFF.with(|o| o.set(off));
}

#[cfg(test)]
pub(super) fn off() -> bool {
    OFF.with(|o| o.get())
}

#[cfg(test)]
thread_local! {
    /// Every tally of cells and combinations too large to count in one table, for the tests; and the
    /// tallies of numbered combinations so far.
    static FEW: std::cell::Cell<(bool, usize)> = const { std::cell::Cell::new((false, 0)) };
}

/// Numbers the combinations every tally's rows hold (`true`), or those of one too large, on this
/// thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_tally_few(few: bool) {
    FEW.with(|f| f.set((few, f.get().1)));
}

/// Tallies of numbered combinations, too large to count in one table, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn numbered_hits() -> usize {
    FEW.with(|f| f.get().1)
}

/// The most groups counted in one table ([`MAX_TALLY_GROUPS`]).
fn tally_groups() -> usize {
    #[cfg(test)]
    if FEW.with(|f| f.get().0) {
        return 0;
    }
    MAX_TALLY_GROUPS
}

#[cfg(not(test))]
pub(super) fn off() -> bool {
    false
}
