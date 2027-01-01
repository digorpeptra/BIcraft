//! Row iterators whose expression is a sum of exact products (`docs/dev/engine.md`, "Expressions computed by
//! blocks"): `SUMX(T, T[a] - T[q] * RELATED(P[b]))`, with parentheses, signs, constants and
//! more terms, computed as one grouped scan per term instead of once per combination of the
//! values the expression reads.
//!
//! Role: evaluate dax-expression aggregation (fast-path)
//!
//! The expression is expanded to terms: a whole-number (or Currency) constant times columns of the
//! table and `RELATED` columns that hold whole numbers or Currency, at most one of them Currency
//! (Currency × Currency is a double). A term's sum per cell comes from one grouped scan
//! ([`Engine::term_sums`]): one factor of the table is summed by the grouped sum kernel (the rows
//! are counted when there is none), the others are read per group. The cells' sums are then added
//! in exact integers.
//!
//! The result is the row-by-row one because:
//!
//! - every row's value, and every value on the way to it, stays below 2^52 units, so the
//!   evaluator's doubles and Currency units hold it exactly and no row overflows; the sums of
//!   Currency are exact integers there too, and those of whole numbers stay below 2^52 as a
//!   whole. A total too large for Currency is the same error. Where every term is a whole number by its
//!   type, the evaluator goes on in whole numbers past what a double holds: the rows' values only have to
//!   fit 64 bits;
//! - a product is blank when a factor is, a sum when both sides are, so a row has a value when
//!   one of its terms does, and a blank term adds nothing;
//! - a row's value is Currency when one of its Currency terms has a value. Rows of both types in
//!   one cell are added as doubles by the evaluator: a cell is given only when a Currency term
//!   has a value in every row, or no whole-number term has one. A Currency term beside a decimal
//!   constant (`T[a] + 2.0`) makes a decimal number: left to the general path.
//!
//! An average (or a count) needs the number of rows with a value: known when a term has one in
//! every row of the cell, or when one term alone has any. Anything else gives `None`, and the
//! evaluator's general path runs. The cells' sums are cached with the grouped scans, so the cells
//! of a visual evaluated one by one share them ([`Engine::terms_total`]).

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;
use bicraft_scan as scan;
use bicraft_scan::pool::Once as _;

use super::super::Bind;
use super::super::currency::Kind;
use super::iterx::{Fused, KPart, Kept, MAX_CELLS, hit, off};
use super::{
    Acc, Agg, ColId, Engine, Entry, EntryKey, FCtx, Fail, PredSet, Scope, TabId, V, folds, rel_key, trace,
};
use crate::preview::bound;

/// Most terms of an expression.
const MAX_TERMS: usize = 8;

/// Most columns of a term.
const MAX_FACTORS: usize = 8;

/// Most groups of one term's scan shared by cells evaluated one by one: beyond, the filter on the
/// column with the most codes restricts the scan instead of grouping it.
const MAX_SHARED_GROUPS: usize = 1 << 22;

/// Rows for each group of a term's scan that make it cost less than computing the expression on vectors, and
/// groups that are few whatever the rows.
const ROWS_PER_GROUP: usize = 8;
const FEW_GROUPS: usize = 1 << 12;

/// Every row's value stays below this (in units), and so do the sums of whole numbers.
const EXACT: u128 = 1 << 52;

/// Currency units of a whole number.
const UNITS: u16 = 10_000;

/// A column of a term: its values per code, and its lookup from a column of the scanned table.
#[derive(Clone)]
struct Factor {
    col: ColId,
    vals: Arc<Vec<Option<i64>>>,
    /// The largest magnitude of `vals`.
    largest: u64,
    part: KPart,
    card: usize,
    /// A column of the scanned table (not a `RELATED` one).
    own: bool,
}

/// A constant times columns.
#[derive(Clone)]
pub(super) struct Term {
    /// The constant, in Currency units when it is one.
    coef: i64,
    /// The product of the constants' magnitudes, each at least 1 (`0 * x` reads `x` all the same).
    size: u128,
    /// One of its factors is Currency.
    cur: bool,
    /// Its value is a decimal number, whatever it holds: a constant (`2.0`) or a column is, and no factor is
    /// Currency (Currency × decimal is Currency).
    real: bool,
    /// Its constants and columns are whole numbers by their types.
    whole: bool,
    factors: Vec<Factor>,
}

/// What tells a term from another in the cache's keys: its constant, whether it is Currency, and
/// its columns.
pub(super) type TermKey = (i64, bool, Vec<ColId>);

/// A term's sum and its rows with a value, per cell.
type CellSums = (Vec<i128>, Vec<u64>);

impl Term {
    fn constant(coef: i64, cur: bool) -> Term {
        Term {
            coef,
            size: u128::from(coef.unsigned_abs().max(1)),
            cur,
            real: false,
            whole: false,
            factors: Vec::new(),
        }
    }

    /// `self * other`; `None`: not an exact product.
    fn times(&self, other: &Term) -> Option<Term> {
        if self.cur && other.cur || self.factors.len().saturating_add(other.factors.len()) > MAX_FACTORS {
            return None;
        }
        Some(Term {
            coef: self.coef.checked_mul(other.coef)?,
            size: self.size.saturating_mul(other.size),
            cur: self.cur || other.cur,
            real: (self.real || other.real) && !self.cur && !other.cur,
            whole: self.whole && other.whole,
            factors: self.factors.iter().chain(&other.factors).cloned().collect(),
        })
    }

    fn negated(mut self) -> Option<Term> {
        self.coef = self.coef.checked_neg()?;
        Some(self)
    }

    /// The largest magnitude of its value in a row, or on the way to it.
    fn largest(&self) -> u128 {
        self.factors
            .iter()
            .fold(self.size, |b, x| b.saturating_mul(u128::from(x.largest.max(1))))
    }

    fn key(&self) -> TermKey {
        (self.coef, self.cur, self.factors.iter().map(|x| x.col).collect())
    }
}

/// Whether the sums of `terms` over `n` rows are those of the rows' values (see the module's
/// notes).
fn exact(terms: &[Term], n: usize) -> bool {
    let cur = terms.iter().any(|x| x.cur);
    let whole = terms.iter().all(|x| x.whole);
    let row = terms.iter().fold(0u128, |sum, x| {
        let units = if cur && !x.cur { u128::from(UNITS) } else { 1 };
        sum.saturating_add(x.largest().saturating_mul(units))
    });
    if whole {
        return row < i64::MAX.unsigned_abs().into();
    }
    let bound = if cur { row } else { row.saturating_mul(n as u128) };
    bound < EXACT
}

/// A column `terms` read (`None`: constants alone).
pub(super) fn column_of(terms: &[Term]) -> Option<ColId> {
    terms.iter().flat_map(|x| &x.factors).map(|x| x.col).next()
}

/// The aggregation of the terms' sums that iterator `f` is.
pub(super) fn terms_agg(f: &str) -> Option<Agg> {
    match f {
        "SUMX" => Some(Agg::Sum),
        "AVERAGEX" => Some(Agg::Avg),
        "COUNTX" | "COUNTAX" => Some(Agg::Count),
        _ => None,
    }
}

impl Engine<'_, '_> {
    /// The row expression `e` over `t` as a sum of terms; `None`: another expression.
    pub(super) fn linear_terms(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        fc: &FCtx,
        depth: usize,
    ) -> Result<Option<Vec<Term>>, Fail> {
        if depth > 16 {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Name { .. } => Ok(constant(e, s).map(|x| {
                let kind = self.kind_in(e, (s.rc, Some(s.fc)), s.env);
                vec![Term {
                    real: !x.cur && matches!(kind, Some(Kind::Real | Kind::Date)),
                    whole: !x.cur && kind == Some(Kind::Int),
                    ..x
                }]
            })),
            Expr::Unary { op, operand, .. } if op == "-" || op == "+" => {
                let terms = self.linear_terms(operand, t, s, fc, d)?;
                Ok(match terms {
                    Some(v) if op == "-" => v.into_iter().map(Term::negated).collect(),
                    other => other,
                })
            }
            Expr::Binary { op, lhs, rhs, .. } if matches!(op.as_str(), "+" | "-" | "*") => {
                let Some(mut a) = self.linear_terms(lhs, t, s, fc, d)? else {
                    return Ok(None);
                };
                let Some(b) = self.linear_terms(rhs, t, s, fc, d)? else {
                    return Ok(None);
                };
                let terms: Option<Vec<Term>> = match op.as_str() {
                    "*" => a.iter().flat_map(|x| b.iter().map(|y| x.times(y))).collect(),
                    "-" => b
                        .into_iter()
                        .map(Term::negated)
                        .collect::<Option<Vec<Term>>>()
                        .map(|b| {
                            a.extend(b);
                            a
                        }),
                    _ => {
                        a.extend(b);
                        Some(a)
                    }
                };
                // (a Currency and a decimal number make a decimal number: not a sum of Currency)
                let decimal = |v: &[Term]| v.iter().any(|x| x.cur) && v.iter().any(|x| x.real);
                Ok(terms.filter(|v| v.len() <= MAX_TERMS && !decimal(v)))
            }
            _ => Ok(self.column_term(e, t, s, fc)?.map(|x| vec![x])),
        }
    }

    /// The term of a column of `t`, or of `RELATED` of a column, holding whole numbers or
    /// Currency.
    fn column_term(&mut self, e: &Expr, t: TabId, s: &Scope, fc: &FCtx) -> Result<Option<Term>, Fail> {
        let (col, part, own) = if let Some(c) = self.own_column(e, t) {
            let Some(l) = self.group_lut(fc, t, c)? else {
                return Ok(None);
            };
            (c, (c, l), true)
        } else {
            let Expr::Call { name, args, .. } = e else {
                return Ok(None);
            };
            if !name.eq_ignore_ascii_case("RELATED") {
                return Ok(None);
            }
            let [
                Some(Expr::Column {
                    table: Some(tn),
                    name: cn,
                    variation: None,
                    ..
                }),
            ] = args.as_slice()
            else {
                return Ok(None);
            };
            let Some(b) = self.col_id(tn, cn) else {
                return Ok(None);
            };
            if self.col_table(b)? == t {
                return Ok(None);
            }
            // the foreign key `RELATED` follows, and the lookup from it to the column's codes
            let mut fk = Vec::new();
            if !self.row_deps(fc, e, t, s.env, &mut fk, 0)? {
                return Ok(None);
            }
            let [fk] = fk.as_slice() else {
                return Ok(None);
            };
            match self.group_lut(fc, t, b)? {
                Some(l) if l.col == *fk && l.map.is_some() => (b, (b, l), false),
                _ => return Ok(None),
            }
        };
        let d = self.col(col)?;
        let (_, all_cur, all_int) = d.kinds();
        // (a column of blanks: its type is the model's)
        if all_cur && all_int && !matches!(self.col_type(col), None | Some(DataType::Int64)) {
            return Ok(None);
        }
        let cur = all_cur && !all_int;
        let vals = if cur {
            self.cur_codes(&d)
        } else if all_int {
            match self.int_codes(col, &d)? {
                None => Some(self.whole_codes(&d)?),
                v => v,
            }
        } else {
            None
        };
        // (one whose rows are blank here has no value to say so)
        let ty = self.col_type(col);
        let real = !cur && ty == Some(DataType::Double);
        let whole = !cur && ty == Some(DataType::Int64);
        let largest = |vals: &[Option<i64>]| vals.iter().flatten().map(|v| v.unsigned_abs()).max();
        Ok(vals.map(|vals| Term {
            coef: 1,
            size: 1,
            cur,
            real,
            whole,
            factors: vec![Factor {
                col,
                largest: *d.derived.get().largest.once(|| largest(&vals).unwrap_or(0)),
                vals,
                part,
                card: d.values.len(),
                own,
            }],
        }))
    }

    /// `f(T, e)` (or `f(FILTER(T, p), e)`, `p` reading the one column `pred` gives) in the filter
    /// context of `s`, `e` a sum of terms: from sums grouped by the columns the context filters,
    /// shared with the other cells of a visual. `None`: another path.
    pub(super) fn terms_total(
        &mut self,
        f: &str,
        body: &Expr,
        pred: Option<(&Expr, ColId)>,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Some(agg) = terms_agg(f).filter(|_| !off()) else {
            return Ok(None);
        };
        let Some(terms) = self.linear_terms(body, t, s, s.fc, 0)? else {
            return Ok(None);
        };
        let Some(c) = column_of(&terms) else {
            return Ok(None);
        };
        let keep = match pred {
            None => None,
            Some((pe, c)) => match self.keep_codes(pe, t, c, s, s.fc)? {
                Some(k) => Some((c, Arc::new(k))),
                None => return Ok(None),
            },
        };
        let (mut keys, mut base) = self.split_filters(s.fc, t, 0)?;
        let n = self.rows(t)?;
        let cells = loop {
            let cells: Vec<KPart> = keys.iter().map(|(g, _, l, _)| (*g, Arc::clone(l))).collect();
            if folds(&keys, 1, n) && self.terms_fit(&terms, t, s.fc, &cells)? {
                break cells;
            }
            if !self.drop_largest(&mut keys, &mut base) {
                return Ok(None);
            }
        };
        let rows = Kept { t, n, base, keep };
        let Some(e) = self.terms_entry(agg, &terms, &rows, s.fc, &cells)? else {
            return Ok(None);
        };
        let sets: Vec<Vec<u32>> = keys.into_iter().map(|(_, set, _, _)| set).collect();
        let groups = e.groups_of(&sets);
        self.tick(groups.len().max(1))?;
        let d = self.col(c)?;
        hit(2);
        self.fold(agg, c, &d, &e, &groups).map(Some)
    }

    /// Whether no term's scan has more than `most` groups: past as many as rows, most rows meet a group of
    /// their own, and reading them by blocks costs less.
    pub(super) fn terms_are_few(
        &mut self,
        terms: &[Term],
        t: TabId,
        fc: &FCtx,
        cells: &[KPart],
        most: usize,
    ) -> Result<bool, Fail> {
        for x in terms {
            let groups = self.term_key(x, t, fc, cells)?.and_then(|(_, f)| f.groups());
            if groups.is_none_or(|g| g > most) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the cells and every term's groups are few enough to share.
    fn terms_fit(&mut self, terms: &[Term], t: TabId, fc: &FCtx, cells: &[KPart]) -> Result<bool, Fail> {
        if cell_count(cells, 0).is_none() {
            return Ok(false);
        }
        for x in terms {
            let fits = self
                .term_key(x, t, fc, cells)?
                .and_then(|(_, f)| f.groups())
                .is_some_and(|g| g <= bound(MAX_SHARED_GROUPS, 8));
            if !fits {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The sums (rows, for [`Agg::Count`]) of `terms` over the rows `rows` of the scanned table,
    /// per combination of the codes of `cells`: kept, or computed and kept. `None`: not surely
    /// the row-by-row result.
    pub(super) fn terms_entry(
        &mut self,
        agg: Agg,
        terms: &[Term],
        rows: &Kept,
        fc: &FCtx,
        cells: &[KPart],
    ) -> Result<Option<Arc<Entry>>, Fail> {
        let Some(col) = self.counted_col(rows.t) else {
            return Ok(None);
        };
        let mut base = Vec::with_capacity(rows.base.len().saturating_add(1));
        for f in &rows.base {
            base.push(self.filter_fp(f)?);
        }
        if let Some((c, codes)) = &rows.keep {
            // (hashed here: a cell's own bitmap is not kept as those of the context's filters)
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (*c, codes).hash(&mut h);
            base.push(h.finish());
        }
        base.sort_unstable();
        let key = EntryKey {
            agg,
            col,
            groups: cells.iter().map(|(g, _)| *g).collect(),
            base,
            rels: rel_key(fc),
            wanted: self.wanted_fps(cells),
            terms: terms.iter().map(Term::key).collect(),
        };
        if self.store_mut()?.refused.contains(&key) {
            return Ok(None);
        }
        if !self.tracing() {
            return self.cached_entry(key, cells, |eng, _| eng.terms_scan(agg, terms, rows, fc, cells));
        }
        let mut cols: Vec<ColId> = Vec::new();
        for c in terms.iter().flat_map(|x| &x.factors).map(|x| x.col) {
            if !cols.contains(&c) {
                cols.push(c);
            }
        }
        self.trace_begin(trace::Kind::Terms, rows.t, &cols, &key.groups, &rows.filters());
        let r = self.cached_entry(key, cells, |eng, _| eng.terms_scan(agg, terms, rows, fc, cells));
        let returned = match &r {
            Ok(Some(_)) => cell_count(cells, rows.n),
            _ => None,
        };
        self.trace_end(returned.is_some(), returned);
        r
    }

    fn terms_scan(
        &mut self,
        agg: Agg,
        terms: &[Term],
        rows: &Kept,
        fc: &FCtx,
        cells: &[KPart],
    ) -> Result<Option<Entry>, Fail> {
        let Some(n) = cell_count(cells, rows.n).filter(|_| exact(terms, rows.n)) else {
            return Ok(None);
        };
        let held = terms.len().saturating_add(2);
        let _cells = self.charge_bytes(
            &move || format!("the sums of {n} groups"),
            n.saturating_mul(24).saturating_mul(held),
        )?;
        let count = agg == Agg::Count;
        let cur = terms.iter().any(|x| x.cur);
        // Currency and whole-number terms: a row's type depends on its blanks
        let mixed = !count && cur && terms.iter().any(|x| !x.cur);
        let mut sums = vec![0i128; n];
        let mut counts = vec![0u64; n];
        let mut with_value = Vec::with_capacity(terms.len());
        for x in terms {
            let Some((s, k)) = self.term_sums(x, count, rows, fc, cells, n)? else {
                return Ok(None);
            };
            let units = if mixed && !x.cur { i128::from(UNITS) } else { 1 };
            for (sum, v) in sums.iter_mut().zip(&s) {
                *sum = sum.saturating_add(v.saturating_mul(units));
            }
            for (most, v) in counts.iter_mut().zip(&k) {
                *most = (*most).max(*v);
            }
            with_value.push(k);
        }
        // a sum needs its cells' types; an average or a count, the number of rows with a value
        if terms.len() > 1 && (mixed || agg != Agg::Sum) {
            let Some((_, all)) = self.term_sums(&Term::constant(1, false), false, rows, fc, cells, n)? else {
                return Ok(None);
            };
            self.tick(n)?;
            for (g, (most, rows)) in counts.iter().zip(&all).enumerate() {
                // each term's rows with a value, in this cell
                let of = || {
                    terms
                        .iter()
                        .zip(&with_value)
                        .map(|(x, k)| (x.cur, k.get(g).copied().unwrap_or(0)))
                };
                let one_type =
                    !mixed || of().all(|(cur, k)| cur || k == 0) || of().any(|(cur, k)| cur && k == *rows);
                let counted = agg == Agg::Sum || most == rows || of().filter(|(_, k)| *k > 0).count() <= 1;
                if !one_type || !counted {
                    return Ok(None);
                }
            }
        }
        let acc = match (count, cur) {
            (true, _) => Acc::Rows(counts),
            (_, true) => Acc::Cur(scan::Sums::new(sums, counts)),
            _ => Acc::Int(scan::Sums::new(sums, counts)),
        };
        Ok(Some(Entry {
            cards: cells.iter().map(|(_, l)| l.card).collect(),
            by: None,
            acc,
        }))
    }

    /// The factor of `x` the grouped scan sums (the column of the table with the most codes;
    /// `None`: the rows are counted) and the scan's key: `cells`, then the other factors.
    fn term_key(
        &mut self,
        x: &Term,
        t: TabId,
        fc: &FCtx,
        cells: &[KPart],
    ) -> Result<Option<(Option<usize>, Fused)>, Fail> {
        let summed = x
            .factors
            .iter()
            .enumerate()
            .filter(|(_, f)| f.own)
            .max_by_key(|(_, f)| f.card)
            .map(|(i, _)| i);
        let mut parts: Vec<KPart> = cells.to_vec();
        for (i, f) in x.factors.iter().enumerate() {
            if Some(i) != summed {
                parts.push((f.part.0, Arc::clone(&f.part.1)));
            }
        }
        Ok(self.fuse(fc, t, &parts)?.map(|f| (summed, f)))
    }

    /// Whether the scans of the exact products `body` adds up over `t` for `cells` have many groups beside the
    /// rows, so that their kernels may not be the cheapest way; `false` for another expression.
    pub(super) fn many_term_groups(
        &mut self,
        body: &Expr,
        t: TabId,
        (s, fc): (&Scope, &FCtx),
        cells: &[KPart],
    ) -> Result<bool, Fail> {
        let n = self.rows(t)?;
        let Some(terms) = self.linear_terms(body, t, s, fc, 0)? else {
            return Ok(false);
        };
        if off() || column_of(&terms).is_none() {
            return Ok(false);
        }
        let most = (n / ROWS_PER_GROUP).max(bound(FEW_GROUPS, 1));
        Ok(!self.terms_are_few(&terms, t, fc, cells, most)? && exact(&terms, n))
    }

    /// The sum of the term `x` and its rows with a value, for each of the `n` combinations of the
    /// codes of `cells` (`count`: the rows alone).
    fn term_sums(
        &mut self,
        x: &Term,
        count: bool,
        rows: &Kept,
        fc: &FCtx,
        cells: &[KPart],
        n: usize,
    ) -> Result<Option<CellSums>, Fail> {
        let t = rows.t;
        let Some((summed, fused)) = self.term_key(x, t, fc, cells)? else {
            return Ok(None);
        };
        let (agg, c) = match summed.and_then(|i| x.factors.get(i)) {
            Some(f) if count => (Agg::Count, f.col),
            Some(f) => (Agg::Sum, f.col),
            None => match self.counted_col(t) {
                Some(c) => (Agg::CountRows, c),
                None => return Ok(None),
            },
        };
        let d = self.col(c)?;
        let entry = if fused.keys.is_empty() {
            // (a whole column's sum is otherwise kept as a value, without its count, and is an
            // error when it overflows although the terms' sum may not)
            let base_fc = rows.context(fc);
            let p = self.pred(&base_fc, t)?;
            let e = match self.agg_entry(agg, c, &d, rows.n, p.as_ref(), &[])? {
                Some(e) => Some(e),
                None => {
                    let p = p.unwrap_or_else(|| PredSet::all(rows.n));
                    self.scan_entry(agg, c, &d, rows.n, p, &[])?
                }
            };
            e.map(Arc::new)
        } else {
            self.entry(agg, c, &d, t, rows.n, fc, rows.filters(), &fused.keys)?
        };
        let Some(entry) = entry else {
            return Ok(None);
        };
        let (of_group, counts): (Option<&scan::Sums>, &[u64]) = match &entry.acc {
            Acc::Cur(sums) | Acc::Int(sums) => (Some(sums), &[]),
            Acc::Rows(v) => (None, v.as_slice()),
            Acc::Blanks(b) => (None, b.nonblank.as_slice()),
            _ => return Ok(None),
        };
        if agg == Agg::Sum && of_group.is_none() {
            return Ok(None);
        }
        let held = of_group.map_or(counts.len(), scan::Sums::len);
        self.tick(held)?;
        let keyed: Vec<&Factor> = x
            .factors
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != summed)
            .map(|(_, f)| f)
            .collect();
        let mut sums = vec![0i128; n];
        let mut with_value = vec![0u64; n];
        let mut codes = vec![0u32; entry.columns()];
        let mut w = super::numbered::Work::default();
        for g in 0..held {
            // (without a summed column, the rows)
            let (sum, k) = of_group.map_or_else(
                || counts.get(g).map_or((0, 0), |k| (i128::from(*k), *k)),
                |s| s.get(g),
            );
            if k == 0 {
                continue;
            }
            entry.codes(g, &mut w, &mut codes);
            // the constant times the keyed factors (a blank one: a blank product)
            let mut product = Some(i128::from(x.coef));
            for (i, f) in keyed.iter().enumerate() {
                let code = fused.code(cells.len().saturating_add(i), &codes);
                product = match (product, f.vals.get(code as usize).copied().flatten()) {
                    (Some(p), Some(v)) => Some(p.saturating_mul(i128::from(v))),
                    _ => None,
                };
            }
            let Some(product) = product else {
                continue;
            };
            let mut cell = 0usize;
            for (i, (_, l)) in cells.iter().enumerate() {
                let code = fused.code(i, &codes) as usize;
                cell = cell.saturating_mul(l.card.max(1)).saturating_add(code);
            }
            if let (Some(s), Some(r)) = (sums.get_mut(cell), with_value.get_mut(cell)) {
                *s = s.saturating_add(sum.saturating_mul(product));
                *r = r.saturating_add(k);
            }
        }
        Ok(Some((sums, with_value)))
    }
}

/// The combinations of the codes of `cells`, when few enough over a table of `rows` rows.
fn cell_count(cells: &[KPart], rows: usize) -> Option<usize> {
    cells
        .iter()
        .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)))
        .filter(|n| *n <= MAX_CELLS.max(rows))
}

/// The term of a whole number, or of a variable holding one or a Currency value.
fn constant(e: &Expr, s: &Scope) -> Option<Term> {
    let whole =
        |x: f64| (x.fract() == 0.0 && x.abs() < EXACT as f64).then(|| Term::constant(x as i64, false));
    match e {
        Expr::Number { text, .. } => whole(text.parse().ok()?),
        Expr::Name { name, .. } => {
            let lower = name.to_lowercase();
            match s.env.iter().rev().find(|(n, _)| *n == lower) {
                Some((_, Bind::S(V::Num(x)) | Bind::C(V::Num(x)) | Bind::D(V::Num(x)))) => whole(*x),
                Some((_, Bind::S(V::Cur(x)) | Bind::C(V::Cur(x)))) => Some(Term::constant(*x, true)),
                _ => None,
            }
        }
        _ => None,
    }
}
