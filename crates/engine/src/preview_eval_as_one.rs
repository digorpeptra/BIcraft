//! The filters given to a query as the value filter behavior of the model reads them (docs/formats/dax-functions.md, "Filters given
//! to a query, and the model's value filter behavior"). Unless the model says *independent*, those on several columns of one table
//! are one filter, of the combinations that are there, and a filter on several columns has in a cell the rows of the cell alone.
//!
//! Nothing of it shows until a filter is taken away. So the filters given stay as they are, each read as fast as alone, and one more
//! stands beside them ([`FKind::AsOne`]), which says nothing by itself: where `ALL` takes some of its columns away, what it leaves is
//! made, once. In the same way the rows of a cell are told by more filters, on the columns that its groups are not by ([`Cut`]).
//!
//! Role: filter column table

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use bicraft_dax::ast::Expr;

use super::storage::cells::CellItem;
use super::{ArgEff, ColId, Engine, FCtx, FKind, Fail, Filter, Narrowed, TabId, hops_to, visible};

/// How deep measures that read one another are followed.
const DEEPEST: usize = 64;

/// Filters on columns of one table that are one.
#[derive(Debug)]
pub(super) struct AsOne {
    of: Vec<Filter>,
    /// What is left of it on some columns, once made.
    left: Mutex<Vec<Left>>,
    /// Its content hash ([`Engine::filter_fp`]), once computed.
    pub(super) fp: OnceLock<u64>,
}

/// The columns still filtered, and by what; `None`: the filters on each of them say it all.
type Left = (Vec<ColId>, Option<Filter>);

impl AsOne {
    pub(super) fn filters(&self) -> &[Filter] {
        &self.of
    }

    /// Whether it is made of the same filters as `other`: the filters of a query are read twice, for its cells and for what
    /// `ALLSELECTED` goes back to.
    pub(super) fn is_same(&self, other: &AsOne) -> bool {
        let same = |(f, g): (&Filter, &Filter)| {
            f.cols == g.cols
                && match (&f.kind, &g.kind) {
                    (FKind::Code(a), FKind::Code(b)) => a == b,
                    (FKind::Codes(a), FKind::Codes(b)) => Arc::ptr_eq(a, b) || a == b,
                    (FKind::Limits(a), FKind::Limits(b)) => Arc::ptr_eq(a, b) || a.told() == b.told(),
                    _ => f.is_same(g),
                }
        };
        self.of.len() == other.of.len() && self.of.iter().zip(&other.of).all(same)
    }
}

/// What a filter on several columns says in each cell of a grouping by some of them: the rows of the cell alone.
pub(super) struct Cut {
    /// The places among the groups of the columns that the filter is on.
    pub(super) at: Vec<usize>,
    pub(super) kept: Rest,
}

/// What an `ALLSELECTED` gives back as it was given: the filters of the cells made of it are no more.
#[derive(Default)]
pub(super) struct GivenBack {
    cols: Vec<HashSet<ColId>>,
    tables: HashSet<TabId>,
}

impl GivenBack {
    pub(super) fn is_empty(&self) -> bool {
        self.cols.is_empty() && self.tables.is_empty()
    }

    /// Whether a filter of a cell on the columns `on` of `table` was made of some of it.
    pub(super) fn made<'c>(&self, table: TabId, on: impl IntoIterator<Item = &'c ColId> + Clone) -> bool {
        self.tables.contains(&table)
            || self
                .cols
                .iter()
                .any(|cols| on.clone().into_iter().all(|c| cols.contains(c)))
    }
}

/// What is left in the cells of each combination of codes of their groups.
pub(super) enum Rest {
    /// The values together of its other columns.
    Values(Vec<ColId>, HashMap<Vec<u32>, Vec<Vec<u32>>>),
    /// The rows of a table given as a filter.
    Rows(TabId, HashMap<Vec<u32>, Vec<u32>>),
}

impl Cut {
    /// The codes of the cell `combo` that tell what is left there.
    pub(super) fn of(&self, combo: &[u32]) -> Vec<u32> {
        let code = |i: &usize| combo.get(*i).copied().unwrap_or(0);
        self.at.iter().map(code).collect()
    }
}

impl Engine<'_, '_> {
    /// Whether the model says that the filters of a query stay apart (`valueFilterBehavior`), as those BIcraft makes do. None said,
    /// *automatic* and *coalesced* are alike (Power BI Desktop 2.161.851.0, G1501).
    pub(super) fn filters_are_independent(&self) -> bool {
        let said = self.model.extra.get("valueFilterBehavior");
        said.and_then(|v| v.as_str())
            .is_some_and(|v| v.eq_ignore_ascii_case("independent"))
    }

    /// The filters that those given to a query are besides, one for each table that several of them are on, each on columns of this
    /// table alone. `given`: what each argument, or each filter of a visual, is.
    pub(super) fn as_one(&self, given: &[&[Filter]]) -> Vec<Filter> {
        let mut tables: Vec<(TabId, Vec<Filter>)> = Vec::new();
        if given.len() < 2 || self.filters_are_independent() {
            return Vec::new();
        }
        for of in given {
            // (rows that lead to other tables, and values of several tables together, are more than one filter)
            let [f] = of else { continue };
            if matches!(
                f.kind,
                FKind::Together(_) | FKind::Link(_) | FKind::Fact(..) | FKind::AsOne(_)
            ) {
                continue;
            }
            match tables.iter_mut().find(|(t, _)| *t == f.table) {
                Some((_, all)) => all.push(f.clone()),
                None => tables.push((f.table, vec![f.clone()])),
            }
        }
        let mut out = Vec::new();
        for (table, of) in tables {
            let mut cols: Vec<ColId> = Vec::new();
            for c in of.iter().flat_map(|f| f.cols.iter()) {
                if !cols.contains(c) {
                    cols.push(*c);
                }
            }
            if of.len() > 1 && cols.len() > 1 {
                out.push(Filter {
                    table,
                    cols: Arc::new(cols),
                    kind: FKind::AsOne(Arc::new(AsOne {
                        of,
                        left: Mutex::default(),
                        fp: OnceLock::new(),
                    })),
                });
            }
        }
        out
    }

    /// [`Engine::as_one`] of the filters that the arguments of a query set.
    pub(super) fn set_as_one(&self, effects: &[ArgEff]) -> Vec<Filter> {
        let given = effects.iter().filter_map(|e| match e {
            ArgEff::Set { filters, .. } => Some(filters.as_slice()),
            _ => None,
        });
        self.as_one(&given.collect::<Vec<_>>())
    }

    /// Takes from `fc` the filters that only what takes a filter away reads, where `values`, all that is asked in it, are sums and
    /// counts of rows: what says nothing is not to be looked at.
    pub(super) fn without_idle<'e>(&mut self, fc: &mut FCtx, values: impl IntoIterator<Item = CellItem<'e>>) {
        let idle = |f: &Filter| matches!(f.kind, FKind::AsOne(_));
        if !fc.filters.iter().any(idle) || !self.groups.is_empty() {
            return;
        }
        for v in values {
            let alone = match v {
                CellItem::Agg(..) => true,
                CellItem::Measure(def) => def.expr.as_ref().is_some_and(|e| self.adds_rows_alone(e, 0)),
                CellItem::Expr(e) => self.adds_rows_alone(e, 0),
            };
            if !alone {
                return;
            }
        }
        fc.filters.retain(|f| !idle(f));
    }

    /// [`Engine::without_idle`] for a visual, under whose filters `fc` its groups are shown.
    pub(super) fn visual_without_idle<'e>(
        &mut self,
        fc: &mut FCtx,
        values: impl IntoIterator<Item = CellItem<'e>>,
    ) {
        let had = fc.filters.len();
        self.without_idle(fc, values);
        if fc.filters.len() != had {
            self.shown_under(fc);
        }
    }

    /// Whether `e` is made of aggregations of columns and of constants alone, by arithmetic, under the filters there are, none, or those
    /// that `ALLSELECTED()` goes back to: no filter on several columns loses one of them.
    fn adds_rows_alone(&mut self, e: &Expr, depth: usize) -> bool {
        let Some(next) = Some(depth.saturating_add(1)).filter(|d| *d < DEEPEST) else {
            return false;
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Column { table, name, .. } => {
                let def = self.measure_def(table.as_deref(), name);
                def.is_some_and(|m| m.expr.as_ref().is_some_and(|e| self.adds_rows_alone(e, next)))
            }
            Expr::Unary { operand, .. } => self.adds_rows_alone(operand, next),
            Expr::Binary { lhs, rhs, .. } => {
                self.adds_rows_alone(lhs, next) && self.adds_rows_alone(rhs, next)
            }
            Expr::Chain { operands, .. } => operands.iter().all(|e| self.adds_rows_alone(e, next)),
            Expr::Call { name, args, .. } => match name.to_ascii_uppercase().as_str() {
                "SUM"
                | "AVERAGE"
                | "MIN"
                | "MAX"
                | "COUNT"
                | "COUNTA"
                | "COUNTBLANK"
                | "DISTINCTCOUNT"
                | "DISTINCTCOUNTNOBLANK"
                | "MEDIAN" => match args.as_slice() {
                    [Some(Expr::Column { table, name, .. })] => {
                        self.measure_def(table.as_deref(), name).is_none()
                    }
                    _ => false,
                },
                "COUNTROWS" => match args.as_slice() {
                    [Some(Expr::Name { name, .. })] => self.table_id(name).is_some(),
                    _ => false,
                },
                "DIVIDE" | "IF" | "COALESCE" | "ISBLANK" | "BLANK" | "ROUND" | "ABS" | "INT" | "NOT"
                | "AND" | "OR" => args.iter().flatten().all(|e| self.adds_rows_alone(e, next)),
                // (every filter goes, or every one comes back: none is left in part)
                "CALCULATE" => match args.as_slice() {
                    [Some(e), Some(Expr::Call { name, args, .. })] => {
                        let all = ["ALL", "ALLSELECTED", "REMOVEFILTERS"];
                        args.iter().all(Option::is_none)
                            && all.iter().any(|f| name.eq_ignore_ascii_case(f))
                            && self.adds_rows_alone(e, next)
                    }
                    _ => false,
                },
                _ => false,
            },
            _ => false,
        }
    }

    /// What is left of `f`, filters that are the one `k`, once the columns `removed` are filtered no more: the combinations of the
    /// others in the rows that it keeps. `None`: the filters that stand on each say it all.
    pub(super) fn left_of_one(
        &mut self,
        f: &Filter,
        k: &AsOne,
        removed: &HashSet<ColId>,
    ) -> Result<Option<Filter>, Fail> {
        let rest: Vec<ColId> = f.cols.iter().filter(|c| !removed.contains(c)).copied().collect();
        let known = |k: &AsOne| {
            let left = k.left.lock().unwrap_or_else(|e| e.into_inner());
            left.iter()
                .find(|(cols, _)| *cols == rest)
                .map(|(_, f)| f.clone())
        };
        if let Some(left) = known(k) {
            return Ok(left);
        }
        let own = FCtx {
            filters: k.of.clone(),
            ..FCtx::default()
        };
        let left = match rest.as_slice() {
            [] => None,
            [c] => {
                let codes = self.values_codes(&own, *c, true)?;
                match says_all(&k.of, *c, codes.len()) {
                    true => None,
                    false => Some(self.codes_filter(*c, &codes)?),
                }
            }
            _ => {
                let combos = self.combos(&own, &rest, Narrowed::All, None)?;
                let kept = combos.iter().map(<[u32]>::to_vec).collect();
                Some(self.values_filter(f.table, &rest, kept)?)
            }
        };
        let mut all = k.left.lock().unwrap_or_else(|e| e.into_inner());
        all.push((rest, left.clone()));
        Ok(left)
    }

    /// The rows of `table` that have one of the combinations `kept` of codes of its columns `cols`.
    fn values_filter(
        &mut self,
        table: TabId,
        cols: &[ColId],
        kept: HashSet<Vec<u32>>,
    ) -> Result<Filter, Fail> {
        Ok(Filter {
            table,
            cols: Arc::new(cols.to_vec()),
            kind: FKind::Rows(self.rows_of_tuples(table, cols, kept)?),
        })
    }

    /// What each filter of `fc` on several columns says in the cells of a grouping by `groups`, where that is less than it says
    /// everywhere: by year under pairs of a land and a year, the lands kept with the year of the cell.
    pub(super) fn cuts(&mut self, fc: &FCtx, groups: &[ColId]) -> Result<Vec<Cut>, Fail> {
        let several = |f: &Filter| f.cols.len() > 1 && !matches!(f.kind, FKind::Link(_));
        if groups.is_empty() || !fc.filters.iter().any(several) || self.filters_are_independent() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        self.cuts_of_rows(fc, groups, &mut out)?;
        // (what the rows of a table lead to goes with them)
        let mut led: HashSet<TabId> = HashSet::new();
        for c in &out {
            if let Rest::Rows(t, _) = c.kept {
                led.extend(self.expanded_in(fc, t).into_iter().map(|(t, _)| t));
            }
        }
        let mut seen: Vec<u64> = Vec::new();
        for f in &fc.filters {
            let (cols, combos) = match &f.kind {
                FKind::Together(k) => {
                    // (said whole by another table, which leads to more of its columns)
                    let whole = fc.filters.iter().any(|g| match &g.kind {
                        FKind::Together(w) if w.columns().len() > k.columns().len() => {
                            w.part(|c| k.columns().contains(c)).fp == k.fp
                        }
                        _ => false,
                    });
                    if whole || seen.contains(&k.fp) {
                        continue;
                    }
                    seen.push(k.fp);
                    (k.columns().to_vec(), Some(k.combos()))
                }
                FKind::AsOne(_) => (f.cols.to_vec(), None),
                FKind::Rows(_) if several(f) && !led.contains(&f.table) => {
                    let of_one =
                        |g: &Filter| matches!(&g.kind, FKind::AsOne(k) if k.of.iter().any(|m| m.is_same(f)));
                    if fc.filters.iter().any(of_one) {
                        continue;
                    }
                    (f.cols.to_vec(), None)
                }
                _ => continue,
            };
            let (at, by): (Vec<usize>, Vec<ColId>) = (groups.iter().copied().enumerate())
                .filter(|(_, g)| cols.contains(g))
                .unzip();
            let rest: Vec<ColId> = cols.iter().filter(|c| !by.contains(c)).copied().collect();
            if by.is_empty() || rest.is_empty() {
                continue;
            }
            let (place_by, place_rest, combos) = match combos {
                Some(combos) => {
                    let place = |c: &ColId| cols.iter().position(|x| x == c).unwrap_or(usize::MAX);
                    (
                        by.iter().map(place).collect(),
                        rest.iter().map(place).collect(),
                        combos,
                    )
                }
                None => {
                    let filters = match &f.kind {
                        FKind::AsOne(k) => k.of.clone(),
                        _ => vec![f.clone()],
                    };
                    let own = FCtx {
                        filters,
                        ..FCtx::default()
                    };
                    let all = [by.as_slice(), &rest].concat();
                    let combos = self.combos(&own, &all, Narrowed::All, None)?;
                    let n = by.len();
                    (
                        (0..n).collect::<Vec<usize>>(),
                        (n..all.len()).collect::<Vec<usize>>(),
                        combos.iter().map(<[u32]>::to_vec).collect(),
                    )
                }
            };
            self.tick(combos.len().saturating_mul(cols.len()))?;
            let pick = |combo: &[u32], at: &[usize]| -> Vec<u32> {
                at.iter().filter_map(|i| combo.get(*i).copied()).collect()
            };
            let mut of: HashMap<Vec<u32>, Vec<Vec<u32>>> = HashMap::new();
            let mut every: HashSet<Vec<u32>> = HashSet::new();
            for combo in &combos {
                let own = pick(combo, &place_rest);
                every.insert(own.clone());
                of.entry(pick(combo, &place_by)).or_default().push(own);
            }
            // (the same in every cell: the filter says it)
            if of.values().any(|own| own.len() < every.len()) {
                out.push(Cut {
                    at,
                    kept: Rest::Values(rest, of),
                });
            }
        }
        Ok(out)
    }

    /// [`Engine::cuts`] of the tables given as filters: the rows of each cell, by the groups that they lead to.
    fn cuts_of_rows(&mut self, fc: &FCtx, groups: &[ColId], out: &mut Vec<Cut>) -> Result<(), Fail> {
        let mut done: Vec<TabId> = Vec::new();
        for f in &fc.filters {
            let t = f.table;
            let every = |eng: &Self, g: &Filter| {
                matches!(g.kind, FKind::Rows(_))
                    && g.cols.len() == eng.table_cols(t).len()
                    && g.cols.len() > 1
            };
            let of_rows = |eng: &Self, g: &Filter| eng.is_of_rows(g, fc, &fc.filters) || every(eng, g);
            if done.contains(&t) || !of_rows(self, f) {
                continue;
            }
            // (the rows of another lead to it)
            let led = fc.filters.iter().any(|g| {
                g.table != t
                    && self.is_of_rows(g, fc, &fc.filters)
                    && self.expanded_in(fc, g.table).iter().any(|(x, _)| *x == t)
            });
            if led {
                continue;
            }
            done.push(t);
            let path = self.expanded_in(fc, t);
            let (mut at, mut read) = (Vec::new(), Vec::new());
            for (i, c) in groups.iter().enumerate() {
                let Some(hops) = hops_to(&path, self.col_table(*c)?) else {
                    continue;
                };
                let led = match hops.is_empty() {
                    true => None,
                    false => Some(self.leads(t, hops)?),
                };
                at.push(i);
                read.push((self.col(*c)?, led));
            }
            if at.is_empty() {
                continue;
            }
            let own = fc.filters.iter().filter(|g| g.table == t && of_rows(self, g));
            let own = FCtx {
                filters: own.cloned().collect(),
                rels: fc.rels.clone(),
                ..FCtx::default()
            };
            let Some(rows) = self.mask(&own, t)? else {
                continue;
            };
            let n = self.rows(t)?;
            self.tick(n.saturating_mul(read.len()))?;
            // (the blank row too, where the filter keeps it: never of the facts)
            let last = match f.kind {
                FKind::Fact(..) => n,
                _ => n.saturating_add(1),
            };
            let mut of: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
            for row in (0..last).filter(|r| visible(Some(&rows), *r)) {
                let codes = read.iter().map(|(d, led)| {
                    let at = match led {
                        None => row,
                        Some(l) => l.get(row).map_or(usize::MAX, |r| *r as usize),
                    };
                    d.codes.get(at).unwrap_or(0)
                });
                let of = of.entry(codes.collect()).or_default();
                of.extend(u32::try_from(row));
            }
            out.push(Cut {
                at,
                kept: Rest::Rows(t, of),
            });
        }
        Ok(())
    }

    /// `f`, told to be one of a cell.
    pub(super) fn of_cell(&mut self, f: Filter) -> Filter {
        let cols = self.cols_of_cell(f.cols.to_vec());
        Filter { cols, ..f }
    }

    /// The columns `cols` of a filter of a cell, held once.
    pub(super) fn cols_of_cell(&mut self, cols: Vec<ColId>) -> Arc<Vec<ColId>> {
        if let Some(held) = self.of_cells.iter().find(|c| ***c == cols) {
            return Arc::clone(held);
        }
        let held = Arc::new(cols);
        self.of_cells.push(Arc::clone(&held));
        held
    }

    /// Whether `f` says the rows of a cell ([`Cut`]), or is what is left of such a filter: `ALLSELECTED` goes back to the filter that it
    /// was made of, whole.
    pub(super) fn is_of_cell(&self, f: &Filter) -> bool {
        self.of_cells.iter().any(|c| Arc::ptr_eq(c, &f.cols))
    }

    /// What of `filters`, in `fc`, the `ALLSELECTED` of some columns gives back as it was given: `whole`, and the tables given as
    /// filters that lead to a table it names. `backs`: these columns, and the filters that it goes back to.
    pub(super) fn given_back(
        &self,
        whole: &[Filter],
        backs: &[(Option<&HashSet<ColId>>, &[Filter])],
        (fc, filters): (&FCtx, &[Filter]),
    ) -> GivenBack {
        let mut out = GivenBack::default();
        out.cols
            .extend(whole.iter().map(|f| f.cols.iter().copied().collect()));
        for (cols, back) in backs {
            let Some(named) = cols else { continue };
            for f in filters.iter().filter(|f| back.iter().any(|b| b.is_same(f))) {
                if !self.led_by(f, (fc, filters), named).is_empty() {
                    out.tables
                        .extend(self.expanded_in(fc, f.table).into_iter().map(|(t, _)| t));
                }
            }
        }
        out
    }

    /// The filters that `cut` is in the cell `combo`, by the relationships of `fc`.
    pub(super) fn cut_filters(&mut self, cut: &Cut, combo: &[u32], fc: &FCtx) -> Result<Vec<Filter>, Fail> {
        let made = self.cut_as_filters(cut, combo, fc)?;
        Ok(made.into_iter().map(|f| self.of_cell(f)).collect())
    }

    fn cut_as_filters(&mut self, cut: &Cut, combo: &[u32], fc: &FCtx) -> Result<Vec<Filter>, Fail> {
        let own = cut.of(combo);
        match &cut.kept {
            Rest::Values(cols, of) => {
                let kept = of.get(&own).map(Vec::as_slice).unwrap_or_default();
                if let [c] = cols.as_slice() {
                    let codes: Vec<u32> = kept.iter().flatten().copied().collect();
                    return Ok(vec![self.codes_filter(*c, &codes)?]);
                }
                let kept: HashSet<Vec<u32>> = kept.iter().cloned().collect();
                let mut tables = HashSet::new();
                for c in cols {
                    tables.insert(self.col_table(*c)?);
                }
                match (tables.len(), tables.iter().next()) {
                    (1, Some(t)) => Ok(vec![self.values_filter(*t, cols, kept)?]),
                    _ => self.kept_filters(fc, cols, kept),
                }
            }
            Rest::Rows(t, of) => {
                let mut rows = vec![false; self.rows(*t)?.saturating_add(1)];
                for r in of.get(&own).into_iter().flatten() {
                    if let Some(kept) = rows.get_mut(*r as usize) {
                        *kept = true;
                    }
                }
                self.rows_filters(fc, *t, rows)
            }
        }
    }
}

/// Whether the filters `of` on the column `c` alone keep no more than `n` values.
fn says_all(of: &[Filter], c: ColId, n: usize) -> bool {
    let mut on = of.iter().filter(|f| f.cols.contains(&c));
    let (Some(f), None) = (on.next(), on.next()) else {
        return false;
    };
    match &f.kind {
        FKind::Code(_) => n == 1,
        FKind::Codes(kept) => kept.iter().filter(|k| **k).count() == n,
        _ => false,
    }
}
