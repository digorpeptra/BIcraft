//! What a report asks of every customer at once (`docs/storage-engine.md`, "Sets of customers"):
//! an aggregation whose `CALCULATE` replaces other filters (a first purchase date whatever the
//! period) and `RANKX` among all of them, over the rows of a table of values or the cells of a
//! grouping. The context of each row differs from the others by the codes of its own columns
//! only, so one grouped scan gives every row's value and one sorted list every rank.
//! Role: evaluate dax-expression measure row (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::Fail;
use super::storage::Ranked;
use super::{
    Agg, Bind, ColId, Combos, Engine, Env, FCtx, FKind, Scope, Tab, V, keyword, place_of, rank_among,
};

/// Ranks per task.
const CHUNK: usize = 1 << 14;

/// Measures followed from one to the next.
const MAX_DEPTH: usize = 16;

/// How `RANKX` ranks.
struct Ranking {
    agg: Agg,
    c: ColId,
    asc: bool,
    dense: bool,
}

impl Engine<'_, '_> {
    /// The values of the column `[name]` an iterator added to `t`, when that is what `e` reads in
    /// its rows ([`Engine::ext_value`]).
    pub(super) fn added_values(&self, t: &Tab, e: &Expr) -> Option<Arc<Vec<V>>> {
        let Tab::Tuples { cols, rows, .. } = t else {
            return None;
        };
        let Expr::Column {
            table: None,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        let at = cols
            .iter()
            .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name))?;
        cols.get(at)?.lin.is_none().then(|| rows.vals(at))
    }

    /// The columns `ALL(columns)` or `ALL(table)` lists.
    pub(super) fn all_columns(&mut self, src: &Expr) -> Option<Vec<ColId>> {
        let Expr::Call { name, args, .. } = src else {
            return None;
        };
        if !name.eq_ignore_ascii_case("ALL") || args.is_empty() {
            return None;
        }
        let mut cols: Vec<ColId> = Vec::new();
        for a in args {
            match a {
                Some(c @ Expr::Column { .. }) => cols.push(self.col_arg(c, &[], "ALL").ok()?),
                Some(Expr::Name { name, .. }) if args.len() == 1 => {
                    let t = self.table_id(name)?;
                    cols.extend(self.tabs.get(t).map(|i| i.cols.clone()).unwrap_or_default());
                }
                _ => return None,
            }
        }
        Some(cols)
    }

    /// `body` for each row of `t` (context transition), when it is `CALCULATE` of one aggregation
    /// with filters that read no row, `RANKX` among `ALL` of the iterated columns, or a measure
    /// that is one of those; `cols`: the model columns of `t` ([`Engine::direct_rows`]). `None`:
    /// the rows are evaluated one by one.
    pub(super) fn each_composed(
        &mut self,
        t: &Tab,
        cols: &[ColId],
        body: &Expr,
        s: &Scope,
        depth: usize,
    ) -> Result<Option<Vec<V>>, Fail> {
        if depth > MAX_DEPTH || t.len() == 0 {
            return Ok(None);
        }
        match body {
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
                self.each_composed(t, cols, body, &inner, depth.saturating_add(1))
            }
            // `[x]` inside the call is the column `[x]` of the row, not the measure of that name
            Expr::Call { args, .. }
                if args
                    .iter()
                    .flatten()
                    .any(|a| depth == 0 && self.added_values(t, a).is_some()) =>
            {
                Ok(None)
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => {
                self.each_calculate(t, cols, args, s)
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RANKX") => {
                let Some(by) = self.ranking(args, cols, s) else {
                    return Ok(None);
                };
                // (a failure is left to the reference, which says it its own way)
                let Some(among) = self.rank_values(args, s).ok().flatten() else {
                    return Ok(None);
                };
                let xs = self.each_agg(t, cols, by.agg, by.c, s)?;
                Ok(xs.and_then(|xs| ranks(&xs, &among, &by)))
            }
            _ => Ok(None),
        }
    }

    /// `CALCULATE(agg, filters…)` for each row of `t`, one model column of distinct values, when
    /// no filter reads the row: the context of a row is then that of any other with its own code
    /// in place of the other's. Two rows' contexts are built by the reference's own code: each
    /// must filter the column by its row's code alone and be the same otherwise, else `None` (a
    /// filter replaces or removes the row's own).
    fn each_calculate(
        &mut self,
        t: &Tab,
        cols: &[ColId],
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(Some(body)) = args.first() else {
            return Ok(None);
        };
        let Some((agg, c)) = self.direct_agg(body, s.env, 0) else {
            return Ok(None);
        };
        let filters = args.get(1..).unwrap_or_default();
        if filters.is_empty() {
            return self.each_agg(t, cols, agg, c, s);
        }
        let [k] = cols else {
            return Ok(None);
        };
        for f in filters {
            if !f.as_ref().is_some_and(|f| self.rowless_filter(f, s.env)) {
                return Ok(None);
            }
        }
        let Some(codes) = self.tuple_codes(t, *k)? else {
            return Ok(None);
        };
        let (Some(a), Some(b)) = (codes.first().copied(), codes.last().copied()) else {
            return Ok(None);
        };
        if a == b {
            return Ok(None);
        }
        let last = codes.len().saturating_sub(1);
        let (Some(fc), Some(other)) = (
            self.context_without(t, 0, *k, a, args, s),
            self.context_without(t, last, *k, b, args, s),
        ) else {
            return Ok(None);
        };
        if self.context_fps(&fc)? != self.context_fps(&other)? {
            return Ok(None);
        }
        self.each_agg(t, cols, agg, c, &Scope { fc: &fc, ..*s })
    }

    /// The context `CALCULATE(…, args…)` evaluates in for row `i` of `t`, without its filter on
    /// `k`; `None` unless that filter is the row's own code `code`, alone.
    fn context_without(
        &mut self,
        t: &Tab,
        i: usize,
        k: ColId,
        code: u32,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Option<FCtx> {
        let mut rc = s.rc.to_vec();
        super::push_row(t, i, &mut rc);
        let mut fc = self.calc_ctx(args, &Scope { rc: &rc, ..*s }).ok()?;
        let mut on = fc
            .filters
            .iter()
            .filter(|f| f.cols.is_empty() || f.cols.contains(&k));
        let (Some(own), None) = (on.next(), on.next()) else {
            return None;
        };
        if own.cols.as_slice() != [k] || !matches!(own.kind, FKind::Code(x) if x == code) {
            return None;
        }
        fc.filters.retain(|f| !f.cols.contains(&k));
        Some(fc)
    }

    /// Whether the `CALCULATE` filter `a` gives the same filter for every row: `ALL`,
    /// `ALLNOBLANKROW`, `REMOVEFILTERS` or `ALLEXCEPT` of tables and columns, or a comparison of a
    /// model column with a constant or a scalar variable.
    pub(super) fn rowless_filter(&mut self, a: &Expr, env: &Env) -> bool {
        match a {
            Expr::Call { name, args, .. } => {
                ["ALL", "ALLNOBLANKROW", "REMOVEFILTERS", "ALLEXCEPT"]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f))
                    && args.iter().flatten().all(|x| match x {
                        Expr::Name { .. } => true,
                        x => self.col_ref(x).is_some(),
                    })
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                matches!(op.as_str(), "=" | "==" | "<>" | "<" | "<=" | ">" | ">=")
                    && ((self.col_ref(lhs).is_some() && fixed(rhs, env))
                        || (fixed(lhs, env) && self.col_ref(rhs).is_some()))
            }
            _ => false,
        }
    }

    /// Whether the values `RANKX` ranks by `body` depend on the filters on the ranked columns: the
    /// context transition replaces those, but the filter arguments of a `CALCULATE` are evaluated
    /// before it, in the context `RANKX` is in (`CALCULATE([m], FILTER(Sales, …))` keeps the rows
    /// of `Sales` seen there, and with them their products).
    pub(super) fn ranks_by_outer(&mut self, body: &Expr, env: &Env) -> bool {
        let Expr::Call { name, args, .. } = body else {
            return false;
        };
        let modifier = |f: &Expr| {
            matches!(f, Expr::Call { name, .. } if ["USERELATIONSHIP", "CROSSFILTER"]
                .iter()
                .any(|m| name.eq_ignore_ascii_case(m)))
        };
        name.eq_ignore_ascii_case("CALCULATE")
            && args
                .iter()
                .skip(1)
                .flatten()
                .any(|f| !modifier(f) && !self.rowless_filter(f, env))
    }

    /// The item `RANKX(ALL(…), [m] …)` of a grouping by `groups` for each of `combos`, when
    /// every grouping column is one of those of `ALL`: the cells rank among the same values.
    pub(super) fn vector_rank(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        if combos.len() == 0 {
            return Ok(None);
        }
        let sc = Scope { fc, rc: &[], ..*s };
        let Some(by) = self.ranking(args, groups, &sc) else {
            return Ok(None);
        };
        let Some(among) = self.rank_values(args, &sc).ok().flatten() else {
            return Ok(None);
        };
        let xs = self.vector_agg(by.agg, by.c, fc, groups, combos)?;
        Ok(xs.and_then(|xs| ranks(&xs, &among, &by)))
    }

    /// The arguments of a `RANKX` that ranks one aggregation among every value of `cols`.
    fn ranking(&mut self, args: &[Option<Expr>], cols: &[ColId], s: &Scope) -> Option<Ranking> {
        let (Some(Some(src)), Some(Some(body))) = (args.first(), args.get(1)) else {
            return None;
        };
        if args.get(2).is_some_and(Option::is_some) || args.len() > 5 {
            return None;
        }
        let all = self.all_columns(src)?;
        if cols.is_empty() || !cols.iter().all(|c| all.contains(c)) {
            return None;
        }
        let word = |i: usize| match args.get(i) {
            Some(Some(e)) => keyword(e).map(Some),
            _ => Some(None),
        };
        let asc = match word(3)?.as_deref() {
            None | Some("DESC") => false,
            Some("ASC") => true,
            Some(_) => return None,
        };
        let dense = match word(4)?.as_deref() {
            None | Some("SKIP") => false,
            Some("DENSE") => true,
            Some(_) => return None,
        };
        let (agg, c) = self.direct_agg(body, s.env, 0)?;
        Some(Ranking { agg, c, asc, dense })
    }
}

/// Whether `e` is a constant or a scalar variable of `env`.
fn fixed(e: &Expr, env: &Env) -> bool {
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
        Expr::Unary { op, operand, .. } => op == "-" && matches!(**operand, Expr::Number { .. }),
        Expr::Name { name, .. } => {
            let lower = name.to_lowercase();
            matches!(
                env.iter().rev().find(|(n, _)| *n == lower),
                Some((_, Bind::S(_) | Bind::C(_)))
            )
        }
        _ => false,
    }
}

/// The rank of each of `xs` among the sorted values, as [`Engine::rankx`] gives it; `None` for a
/// value that is no number or not one that sorts.
fn ranks(xs: &[V], among: &Ranked, by: &Ranking) -> Option<Vec<V>> {
    let rank = |v: &V| {
        let x = place_of(v).ok()?;
        if x.0.is_nan() {
            return None;
        }
        Some(rank_among(among, x, by.asc, by.dense))
    };
    let parts = bicraft_scan::pool::map(xs.len().div_ceil(CHUNK), |k| {
        let from = k.saturating_mul(CHUNK);
        xs.iter()
            .skip(from)
            .take(CHUNK)
            .map(rank)
            .collect::<Option<Vec<V>>>()
    })?;
    let mut out = Vec::with_capacity(xs.len());
    for p in parts {
        out.extend(p?);
    }
    Some(out)
}
