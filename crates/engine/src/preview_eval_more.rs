//! Lookup, filter-information, non-blank and statistical functions of the DAX evaluator
//! ([`super`]): `LOOKUPVALUE`, `CONTAINS`, `CONTAINSROW`, `HASONEFILTER`, `ISCROSSFILTERED`,
//! `FILTERS`, `FIRSTNONBLANK`, `LASTNONBLANK`, `FIRSTNONBLANKVALUE`, `LASTNONBLANKVALUE`,
//! `RELATEDTABLE`, `PRODUCT`, `PRODUCTX`, `GEOMEAN`, `GEOMEANX`, `MEDIANX`, `PERCENTILE.INC`,
//! `PERCENTILE.EXC`, `PERCENTILEX.INC`, `PERCENTILEX.EXC`, `STDEVX.S`, `STDEVX.P`, `VARX.S`,
//! `VARX.P`, `MAXA`, `MINA`, `AVERAGEA`, `RANK.EQ`, `ERROR`.
//!
//! Checked against the engine of Power BI Desktop 2.159 (`tests/dax_coverage`):
//! - `LOOKUPVALUE` ignores the filter context (`CALCULATE(LOOKUPVALUE(…), Product[Category] =
//!   "Toys")` still finds a product of another category); several distinct results are an error
//!   unless an alternate result is given; the search columns are columns of the result's table;
//! - `FILTERS(column)` lists the values the filters on that column allow, every value (with the
//!   blank row) when it has none; `HASONEFILTER` is "`FILTERS` has one row" for a filtered column;
//!   `ISCROSSFILTERED` is true when a filter reaches the column's table, directly or through
//!   relationships;
//! - `FIRSTNONBLANK(column, expression)` evaluates the expression for each value of the column in
//!   the context (ascending), with that value as row context (a measure sees it as a filter);
//!   `FIRSTNONBLANKVALUE` adds the value to the filter context, so `SUM(…)` is that value's
//!   (Learn, FIRSTNONBLANKVALUE).

use std::collections::HashSet;

use bicraft_dax::ast::Expr;
use bicraft_scan::pool::Looking as _;

use super::super::{Fail, Nth, number_order};
use super::ranks::InOrder;
use super::{
    ColId, Dir, Engine, FCtx, FKind, RowB, Scope, TCol, Tab, TabId, V, arg, dax_error, lineage_at, need, num,
    place_of, strictly_equal, unsupported, visible, whole_median,
};

/// Scalar functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    matches!(
        up,
        "LOOKUPVALUE"
            | "ERROR"
            | "CONTAINS"
            | "CONTAINSROW"
            | "HASONEFILTER"
            | "ISCROSSFILTERED"
            | "FIRSTNONBLANKVALUE"
            | "LASTNONBLANKVALUE"
            | "PRODUCT"
            | "PRODUCTX"
            | "GEOMEAN"
            | "GEOMEANX"
            | "MEDIANX"
            | "PERCENTILE.INC"
            | "PERCENTILE.EXC"
            | "PERCENTILEX.INC"
            | "PERCENTILEX.EXC"
            | "STDEVX.S"
            | "STDEVX.P"
            | "VARX.S"
            | "VARX.P"
            | "MAXA"
            | "MINA"
            | "AVERAGEA"
            | "RANK.EQ"
    )
}

/// A statistic of the numbers `xs`: a product multiplies them in their order, a sum is rounded once.
pub(super) fn statistic(up: &str, xs: &[f64]) -> Result<V, Fail> {
    let n = xs.len() as f64;
    match up {
        "PRODUCT" | "PRODUCTX" => Ok(if xs.is_empty() {
            V::Blank
        } else {
            V::Num(xs.iter().product())
        }),
        "GEOMEAN" | "GEOMEANX" => {
            if xs.is_empty() {
                return Ok(V::Blank);
            }
            if xs.iter().any(|x| *x <= 0.0) {
                return dax_error(format!("{up}() of a number that is not positive"));
            }
            let mut logs = bicraft_scan::RealSum::NEW;
            xs.iter().looking().for_each(|x| logs.add(x.ln()));
            Ok(V::Num((logs.value() / n).exp()))
        }
        "STDEVX.S" | "STDEVX.P" | "VARX.S" | "VARX.P" => {
            let population = up.ends_with('P');
            let var = bicraft_scan::variance_of(xs.iter().map(|x| (*x, 1)), !population);
            Ok(deviated(up.starts_with("STDEV"), var))
        }
        _ => unsupported(format!("{up}() is not evaluated by the preview")),
    }
}

/// The variance `var` (`None`: of no number), or its root for a standard deviation (`root`).
pub(super) fn deviated(root: bool, var: Option<f64>) -> V {
    var.map_or(V::Blank, |x| V::Num(if root { x.sqrt() } else { x }))
}

/// The deviation or the variance `up` of values that are all amounts, blanks aside, from their units: a decimal number.
/// `None`: another statistic, or other values.
pub(super) fn amounts_spread<'v>(up: &str, vals: impl Iterator<Item = &'v V>) -> Option<V> {
    if !matches!(up, "STDEVX.S" | "STDEVX.P" | "VARX.S" | "VARX.P") {
        return None;
    }
    let mut units = bicraft_scan::Moments::default();
    for v in vals.looking() {
        match v {
            V::Blank => {}
            V::Cur(n) => units.add_times(i128::from(*n), 1),
            _ => return None,
        }
    }
    of_units(up, &units)
}

/// The deviation or the variance `up` of amounts from the moments of their units; `None`: there are none.
pub(super) fn of_units(up: &str, units: &bicraft_scan::Moments) -> Option<V> {
    (units.count() > 0).then(|| {
        let var = crate::preview::currency::of_squares(units.variance_in(0, !up.ends_with('P')));
        deviated(up.starts_with("STDEV"), Some(var))
    })
}

/// The values sorted, blanks aside, when all are whole numbers and a double may not hold one.
fn big_wholes(vals: &[V]) -> Option<Vec<i64>> {
    if !vals.iter().any(|v| matches!(v, V::Whole(_))) {
        return None;
    }
    let mut xs = vals
        .iter()
        .filter(|v| !v.is_blank())
        .map(V::as_whole)
        .collect::<Option<Vec<i64>>>()?;
    xs.sort_unstable();
    Some(xs)
}

/// What `ALLEXCEPT` says as a table that sees the row the unmatched ones lead to.
pub(super) fn blank_of_the_others<R>() -> Result<R, Fail> {
    unsupported(
        "ALLEXCEPT() as a table that has a blank row for values without a match: the reference \
         does not say whether it is one of its rows",
    )
}

/// The numbers among the values of [`Engine::values_of`], blanks aside.
fn numbers_of(up: &str, vals: &[V], iterator: bool) -> Result<Vec<f64>, Fail> {
    let mut out = Vec::with_capacity(vals.len());
    for v in vals {
        match v {
            V::Blank => {}
            V::Text(_) if up.ends_with('A') && !iterator => out.push(0.0),
            V::Bool(b) if up.ends_with('A') && !iterator => out.push(f64::from(u8::from(*b))),
            V::Text(_) => return dax_error(format!("{up}() of text values")),
            other => {
                if let Some(x) = num(other)? {
                    out.push(x);
                }
            }
        }
    }
    Ok(out)
}

/// `AVERAGEA`, `MAXA` or `MINA` of the values of a column.
pub(super) fn of_every_value(up: &str, vals: &[V]) -> Result<V, Fail> {
    if let Some(xs) = big_wholes(vals) {
        let best = match up {
            "AVERAGEA" => {
                let sum: i128 = xs.iter().map(|x| i128::from(*x)).sum();
                return Ok(V::Num(sum as f64 / xs.len() as f64));
            }
            "MAXA" => xs.last(),
            _ => xs.first(),
        };
        return Ok(best.map_or(V::Blank, |n| V::whole(*n)));
    }
    let xs = numbers_of(up, vals, false)?;
    if up == "AVERAGEA" {
        return Ok(match xs.len() {
            0 => V::Blank,
            // (exact, as the sum of `AVERAGE`: the same whatever the order of the rows)
            n => V::Num(super::real_sum(xs.iter().map(|x| (*x, 1))) / n as f64),
        });
    }
    let best = xs.into_iter().reduce(|a, x| {
        if up == "MAXA" {
            super::most_of(a, x)
        } else {
            a.min(x)
        }
    });
    Ok(best.map_or(V::Blank, V::Num))
}

/// The statistic `up` of the values `vals` of an `iterator`'s expression, or of a column; `nth`: the percentile asked.
pub(super) fn of_listed(
    up: &str,
    vals: &[V],
    iterator: bool,
    nth: impl FnOnce() -> Result<f64, Fail>,
) -> Result<V, Fail> {
    if up == "MEDIANX"
        && let Some(xs) = big_wholes(vals)
    {
        let xs: Vec<(i64, u64)> = xs.into_iter().map(|x| (x, 1)).collect();
        return Ok(whole_median(&xs, xs.len() as u64));
    }
    if let Some(v) = amounts_spread(up, vals.iter()) {
        return Ok(v);
    }
    let mut xs = numbers_of(up, vals, iterator)?;
    match up {
        "MEDIANX" | "PERCENTILE.INC" | "PERCENTILE.EXC" | "PERCENTILEX.INC" | "PERCENTILEX.EXC" => {
            xs.sort_by(|a, b| number_order(*a, *b));
            if xs.is_empty() {
                return Ok(V::Blank);
            }
            let k = if up == "MEDIANX" { 0.5 } else { nth()? };
            match Nth::new(up, k).of_sorted(&xs) {
                Some(x) => Ok(V::Num(x)),
                None => dax_error(format!("{up}(): the percentile is out of range")),
            }
        }
        _ => statistic(up, &xs),
    }
}

impl Engine<'_, '_> {
    /// Values of column `c` on the rows of its table visible in `fc` (one per row).
    fn column_values(&mut self, c: ColId, fc: &FCtx) -> Result<Vec<V>, Fail> {
        let t = self.col_table(c)?;
        let rows = self.visible_rows(fc, t)?;
        let d = self.col(c)?;
        Ok(rows
            .iter()
            .map(|r| {
                let code = d.codes.get(*r as usize).unwrap_or(0);
                V::of_code(&d.values, code)
            })
            .collect())
    }

    /// `PERCENTILE…` of a column of numbers, through the grouped scans; `None`: its values are read.
    fn percentile_by_scan(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
        iterator: bool,
    ) -> Result<Option<V>, Fail> {
        let (c, k) = if iterator {
            let (src, body) = (need(args, 0, up)?, need(args, 1, up)?);
            (self.percentile_column(src, body, s), need(args, 2, up)?)
        } else {
            (
                Some(self.col_arg(need(args, 0, up)?, s.rc, up)?),
                need(args, 1, up)?,
            )
        };
        match c {
            Some(c) => self.percentile_stored(up, c, k, s),
            None => Ok(None),
        }
    }

    /// The values of a column (`col_fn`) or of an iterator's expression.
    fn values_of(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
        iterator: bool,
    ) -> Result<Vec<V>, Fail> {
        if iterator {
            let t = self.table(need(args, 0, up)?, s)?;
            self.each(&t, need(args, 1, up)?, s)
        } else {
            let c = self.col_arg(need(args, 0, up)?, s.rc, up)?;
            self.column_values(c, s.fc)
        }
    }

    /// The filter context with only the filters on column `c`.
    fn direct_filters(fc: &FCtx, c: ColId) -> FCtx {
        FCtx {
            filters: fc
                .filters
                .iter()
                .filter(|f| f.cols.contains(&c))
                .cloned()
                .collect(),
            ..FCtx::default()
        }
    }

    /// Whether a filter of `fc` reaches table `t` (on `t` itself or through relationships).
    pub(super) fn crossfiltered(&self, fc: &FCtx, t: TabId) -> bool {
        self.reaches(fc, fc.filters.iter().map(|f| f.table).collect(), t)
    }

    /// Whether a filter on one of the tables `reached` reaches the table `t` by the relationships of `fc`.
    pub(super) fn reaches(&self, fc: &FCtx, mut reached: HashSet<TabId>, t: TabId) -> bool {
        let mut frontier: Vec<TabId> = reached.iter().copied().collect();
        while let Some(x) = frontier.pop() {
            for r in 0..self.rels.len() {
                let (active, dir) = self.rel_state(fc, r);
                let Some(rel) = self.rels.get(r) else { continue };
                if !active || dir == Dir::None {
                    continue;
                }
                // filters flow from the one side into the many side, both ways when Both
                let next = if rel.to_t == x {
                    Some(rel.from_t)
                } else if rel.from_t == x && dir == Dir::Both {
                    Some(rel.to_t)
                } else {
                    None
                };
                if let Some(n) = next
                    && reached.insert(n)
                {
                    frontier.push(n);
                }
            }
        }
        reached.contains(&t)
    }

    /// `FIRSTNONBLANK` / `LASTNONBLANK`: the first (last) value of a column for which the
    /// expression is not blank, with that expression's value; so do `FIRSTNONBLANKVALUE` and
    /// `LASTNONBLANKVALUE`.
    fn non_blank(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<(ColId, V, V)>, Fail> {
        let col = need(args, 0, up)?;
        let c = self.col_arg(col, s.rc, up)?;
        let body = need(args, 1, up)?;
        let by_value = up.ends_with("VALUE");
        let fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        let codes = self.values_codes(&fc, c, true)?;
        let d = self.col(c)?;
        let value = |i: usize| {
            let code = codes.get(i).copied().unwrap_or(0);
            V::of_code(&d.values, code)
        };
        // the first ones, then the others: most often one of the first answers
        let order = InOrder::new(self.lang, codes.len(), up.starts_with("LAST"), value);
        let mut tried = 0usize;
        let mut turn = order.next(tried).into_iter();
        let cols = std::sync::Arc::new(vec![TCol::of(c)]);
        loop {
            let Some(i) = turn.next() else {
                turn = order.next(tried).into_iter();
                if turn.len() == 0 {
                    break;
                }
                continue;
            };
            tried = tried.saturating_add(1);
            let v = value(i);
            let mut rc: Vec<RowB> = s.rc.to_vec();
            rc.push(RowB::Tuple {
                cols: std::sync::Arc::clone(&cols),
                vals: vec![v.clone()],
            });
            let inner = Scope {
                fc: &fc,
                rc: &rc,
                ..*s
            };
            // (the value functions add the column's value to the filter context, the others leave that to a
            // measure's own transition)
            let r = match by_value {
                true => {
                    let fc = self.transitioned(&fc, rc.get(s.rc.len()..).unwrap_or_default())?;
                    self.scalar(body, &Scope { fc: &fc, ..inner })?
                }
                false => self.scalar(body, &inner)?,
            };
            if !r.is_blank() {
                return Ok(Some((c, v, r)));
            }
        }
        Ok(None)
    }

    /// `FIRSTNONBLANK` and `LASTNONBLANK` of "a table with a single column" (Learn, FIRSTNONBLANK): its
    /// values in the current context, tried in their order.
    fn non_blank_of_table(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let (src, body) = (need(args, 0, up)?, need(args, 1, up)?);
        if !self.is_table_expr(src, s.env) {
            return unsupported(format!("{up}() of something other than a column or a table"));
        }
        let t = self.table(src, s)?;
        let t = self.level_view(t, &[])?;
        let cols = self.tab_cols(&t);
        let [col] = cols.as_slice() else {
            return unsupported(format!(
                "{up}() of a table of {} columns: the reference describes one of a single column",
                cols.len()
            ));
        };
        let col = std::sync::Arc::new(vec![col.clone()]);
        let vals: Vec<V> = self
            .tab_values(&t)?
            .iter()
            .filter_map(|r| r.first().cloned())
            .collect();
        let value = |i: usize| vals.get(i).cloned().unwrap_or(V::Blank);
        let order = InOrder::new(self.lang, vals.len(), up.starts_with("LAST"), value);
        let mut tried = 0usize;
        loop {
            let turn = order.next(tried);
            if turn.is_empty() {
                return Ok(Tab::tuples(col.to_vec(), Vec::new()));
            }
            for i in turn {
                tried = tried.saturating_add(1);
                self.tick(1)?;
                let v = value(i);
                let mut rc: Vec<RowB> = s.rc.to_vec();
                rc.push(RowB::Tuple {
                    cols: std::sync::Arc::clone(&col),
                    vals: vec![v.clone()],
                });
                if !self.scalar(body, &Scope { rc: &rc, ..*s })?.is_blank() {
                    return Ok(Tab::tuples(col.to_vec(), vec![vec![v]]));
                }
            }
        }
    }

    /// The table of `ALLEXCEPT(table, column, …)` and the columns whose filters it keeps.
    pub(super) fn except_cols(
        &mut self,
        args: &[Option<Expr>],
        rc: &[RowB],
    ) -> Result<(TabId, HashSet<ColId>), Fail> {
        let Some(Expr::Name { name, .. }) = arg(args, 0) else {
            return unsupported("ALLEXCEPT() of something other than a table");
        };
        let Some(t) = self.table_id(name) else {
            return unsupported(format!("ALLEXCEPT() of unknown table `{name}`"));
        };
        let mut kept = HashSet::new();
        for a in args.iter().skip(1).flatten() {
            match a {
                Expr::Name { name, .. } => {
                    if let Some(x) = self.table_id(name) {
                        kept.extend(self.table_cols(x));
                    }
                }
                other => {
                    kept.insert(self.col_arg(other, rc, "ALLEXCEPT")?);
                }
            }
        }
        Ok((t, kept))
    }

    /// `ALLEXCEPT` read as a table: "a table with all filters removed except for the filters on the
    /// specified columns" (Learn, ALLEXCEPT). Whether it then holds the blank row of the unmatched
    /// facts, as `ALL` does, the page does not say.
    fn all_except(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let (t, kept) = self.except_cols(args, s.rc)?;
        let mut fc = s.fc.child();
        let gone: HashSet<ColId> = fc
            .filters
            .iter()
            .flat_map(|f| f.cols.iter().copied())
            .filter(|c| !kept.contains(c))
            .collect();
        self.remove_cols(&mut fc.filters, &gone)?;
        // (a link has its rows from filters on columns of another table)
        fc.filters
            .retain(|f| f.cols.iter().all(|c| kept.contains(c)) && !matches!(f.kind, FKind::Link(_)));
        if self.has_blank_row(t)? {
            let n = self.rows(t)?;
            if visible(self.mask(&fc, t)?.as_ref(), n) {
                return blank_of_the_others();
            }
        }
        let rows = self.visible_rows(&fc, t)?;
        Ok(Tab::rows_of(t, rows))
    }

    /// `USERCULTURE()`: "the locale (language code-country code) for the current user" (Learn,
    /// USERCULTURE), here the language the reader has the translations shown in, else the one of the
    /// visuals' texts.
    pub(super) fn user_culture(&mut self) -> Result<V, Fail> {
        if !self.ctx.st.computing.is_empty() || self.ctx.s.model.is_none() {
            return unsupported(
                "USERCULTURE() in a calculated table or column: a refresh gives it the language of no reader, \
                 which the reference does not name",
            );
        }
        if self.ctx.st.row_filters {
            return unsupported("USERCULTURE() in the row filter of a role");
        }
        let tag = match self.ctx.s.display_culture_now() {
            Some(c) => c,
            None => self.ctx.s.ui_language_now().tag().to_string(),
        };
        if !tag.contains('-') {
            return unsupported(format!(
                "USERCULTURE() where the language chosen, `{tag}`, has no country: choose one as `fr-FR`"
            ));
        }
        Ok(V::Text(tag))
    }

    /// Table functions of this module: `ALLEXCEPT`, `FILTERS`, `FIRSTNONBLANK`, `LASTNONBLANK`,
    /// `RELATEDTABLE`.
    pub(super) fn more_table(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        Ok(Some(match up {
            "FILTERS" => {
                let c = self.col_arg(need(args, 0, up)?, s.rc, up)?;
                let sub = Self::direct_filters(s.fc, c);
                let codes = self.values_codes(&sub, c, true)?;
                Tab::of_codes(c, self.col(c)?, codes)
            }
            "ALLEXCEPT" => self.all_except(args, s)?,
            "FIRSTNONBLANK" | "LASTNONBLANK" if !matches!(arg(args, 0), Some(Expr::Column { .. })) => {
                self.non_blank_of_table(up, args, s)?
            }
            "FIRSTNONBLANK" | "LASTNONBLANK" => match self.non_blank(up, args, s)? {
                Some((c, v, _)) => Tab::tuples(vec![TCol::of(c)], vec![vec![v]]),
                None => {
                    let c = self.col_arg(need(args, 0, up)?, s.rc, up)?;
                    Tab::empty_of(c)
                }
            },
            "RELATEDTABLE" => {
                let Some(Expr::Name { name, .. }) = arg(args, 0) else {
                    return unsupported("RELATEDTABLE() of something other than a table");
                };
                let Some(t) = self.table_id(name) else {
                    return unsupported(format!("RELATEDTABLE() of unknown table `{name}`"));
                };
                let fc = self.transitioned(s.fc, s.rc)?;
                let rows = self.visible_rows(&fc, t)?;
                Tab::rows_of(t, rows)
            }
            _ => return Ok(None),
        }))
    }

    pub(super) fn more_function(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        match up {
            "LOOKUPVALUE" => self.lookupvalue(args, s),
            // an evaluation error with the given text (caught by IFERROR and ISERROR)
            "ERROR" => {
                let text = super::text_of(&self.scalar(need(args, 0, up)?, s)?);
                dax_error(text)
            }
            "CONTAINS" => {
                let t = self.table(need(args, 0, up)?, s)?;
                let cols = self.tab_cols(&t);
                // a constant is looked up as the column stores texts (Desktop 2.161.732.0:
                // `CONTAINS(Words, Words[Word], "ωmega")` not true of `Ωmega` alone)
                let mut want: Vec<(usize, V, bool)> = Vec::new();
                let mut i = 1usize;
                while i < args.len() {
                    let ce = need(args, i, up)?;
                    // a model column of the table, or `[name]` naming a column the table computes
                    let (pos, lin) = match self.col_arg(ce, s.rc, up) {
                        Ok(c) => match lineage_at(&cols, c) {
                            Some(pos) => (pos, Some(c)),
                            None => return unsupported("CONTAINS() of a column that is not in the table"),
                        },
                        Err(err) => match ce {
                            Expr::Column {
                                table: None,
                                name,
                                variation: None,
                                ..
                            } => match cols
                                .iter()
                                .position(|x| x.lin.is_none() && self.tcol_name(x).eq_ignore_ascii_case(name))
                            {
                                Some(pos) => (pos, None),
                                None => return Err(err),
                            },
                            _ => return Err(err),
                        },
                    };
                    let e = need(args, i.saturating_add(1), up)?;
                    let v = self.scalar(e, s)?;
                    let stored = match lin.filter(|c| self.imported_col(*c)) {
                        Some(c) => {
                            let ct = self.col_table(c)?;
                            self.is_constant(e, ct, s)?
                        }
                        None => false,
                    };
                    want.push((pos, v, stored));
                    i = i.saturating_add(2);
                }
                let keys = self.text_keys();
                let rows = self.tab_values(&t)?;
                for r in rows.iter() {
                    let mut all = true;
                    for (pos, v, stored) in &want {
                        let cell = r.get(*pos).cloned().unwrap_or(V::Blank);
                        let same = if *stored {
                            super::same_value(&cell, v, &keys, true)
                        } else {
                            strictly_equal(&cell, v)
                        };
                        if !same.unwrap_or(false) {
                            all = false;
                            break;
                        }
                    }
                    if all {
                        return Ok(V::Bool(true));
                    }
                }
                Ok(V::Bool(false))
            }
            "CONTAINSROW" => {
                let t = self.table(need(args, 0, up)?, s)?;
                // a constant against a model column's values is looked up as the column stores
                // texts (Desktop 2.161.732.0), other values compare by `==`
                let lins: Vec<Option<ColId>> = self.tab_cols(&t).iter().map(|c| c.lin).collect();
                let mut want = Vec::new();
                for i in 1..args.len() {
                    let e = need(args, i, up)?;
                    let stored = match lins
                        .get(i.saturating_sub(1))
                        .copied()
                        .flatten()
                        .filter(|c| self.imported_col(*c))
                    {
                        Some(c) => {
                            let ct = self.col_table(c)?;
                            self.is_constant(e, ct, s)?
                        }
                        None => false,
                    };
                    want.push((self.scalar(e, s)?, stored));
                }
                let keys = self.text_keys();
                let rows = self.tab_values(&t)?;
                for r in rows.iter() {
                    if r.len() != want.len() {
                        return dax_error("CONTAINSROW(): the table and the values have different widths");
                    }
                    if r.iter().zip(&want).all(|(a, (b, stored))| {
                        if *stored {
                            super::same_value(a, b, &keys, true).unwrap_or(false)
                        } else {
                            strictly_equal(a, b).unwrap_or(false)
                        }
                    }) {
                        return Ok(V::Bool(true));
                    }
                }
                Ok(V::Bool(false))
            }
            "HASONEFILTER" => {
                let c = self.col_arg(need(args, 0, up)?, s.rc, up)?;
                if !s.fc.filters.iter().any(|f| f.cols.contains(&c)) {
                    return Ok(V::Bool(false));
                }
                let sub = Self::direct_filters(s.fc, c);
                Ok(V::Bool(self.values_codes(&sub, c, true)?.len() == 1))
            }
            "ISCROSSFILTERED" => {
                let t = match need(args, 0, up)? {
                    Expr::Name { name, .. } => match self.table_id(name) {
                        Some(t) => t,
                        None => return unsupported(format!("ISCROSSFILTERED() of unknown table `{name}`")),
                    },
                    other => {
                        let c = self.col_arg(other, s.rc, up)?;
                        self.col_table(c)?
                    }
                };
                Ok(V::Bool(self.crossfiltered(s.fc, t)))
            }
            "FIRSTNONBLANKVALUE" | "LASTNONBLANKVALUE" => {
                Ok(self.non_blank(up, args, s)?.map_or(V::Blank, |(_, _, r)| r))
            }
            "MAXA" | "MINA" | "AVERAGEA" => {
                let vals = self.values_of(up, args, s, false)?;
                of_every_value(up, &vals)
            }
            "RANK.EQ" => {
                let v = self.scalar(need(args, 0, up)?, s)?;
                let c = self.col_arg(need(args, 1, up)?, s.rc, up)?;
                let asc = match arg(args, 2) {
                    Some(e) => match super::keyword(e).as_deref() {
                        Some("ASC") => true,
                        Some("DESC") => false,
                        _ => num(&self.scalar(e, s)?)?.unwrap_or(0.0) != 0.0,
                    },
                    None => false,
                };
                if v.is_blank() {
                    return Ok(V::Blank);
                }
                let v = place_of(&v)?;
                let mut xs = Vec::new();
                for x in self.column_values(c, s.fc)? {
                    if !x.is_blank() {
                        xs.push(place_of(&x)?);
                    }
                }
                if !xs.contains(&v) {
                    // (as its page says)
                    return Ok(V::Blank);
                }
                let better = xs.iter().filter(|x| if asc { **x < v } else { **x > v }).count();
                Ok(V::Num(better.saturating_add(1) as f64))
            }
            _ => {
                let iterator = matches!(
                    up,
                    "PRODUCTX"
                        | "GEOMEANX"
                        | "MEDIANX"
                        | "PERCENTILEX.INC"
                        | "PERCENTILEX.EXC"
                        | "STDEVX.S"
                        | "STDEVX.P"
                        | "VARX.S"
                        | "VARX.P"
                );
                if up.starts_with("PERCENTILE")
                    && let Some(v) = self.percentile_by_scan(up, args, s, iterator)?
                {
                    return Ok(v);
                }
                let vals = self.values_of(up, args, s, iterator)?;
                of_listed(up, &vals, iterator, || {
                    let ki = if iterator { 2 } else { 1 };
                    Ok(num(&self.scalar(need(args, ki, up)?, s)?)?.unwrap_or(0.0))
                })
            }
        }
    }

    /// The rows of `t` where each column of `search` holds its value, each row read.
    fn rows_that_hold(&mut self, t: TabId, search: &[(ColId, V, bool)]) -> Result<Vec<u32>, Fail> {
        #[cfg(test)]
        super::lookup::count(true);
        let keys = self.text_keys();
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(search.len().max(1)))?;
        let datas = search
            .iter()
            .map(|(c, _, _)| self.col(*c))
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = Vec::new();
        for (row, at) in (0..n).zip(0u32..) {
            let mut all = true;
            for (d, (_, v, stored)) in datas.iter().zip(search) {
                let code = d.codes.get(row).unwrap_or(0);
                let cell = V::of_code(&d.values, code);
                let same = if *stored {
                    super::same_value(&cell, v, &keys, true)?
                } else {
                    strictly_equal(&cell, v)?
                };
                if !same {
                    all = false;
                    break;
                }
            }
            if all {
                rows.push(at);
            }
        }
        Ok(rows)
    }

    fn lookupvalue(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let f = "LOOKUPVALUE";
        let rc = self.col_arg(need(args, 0, f)?, s.rc, f)?;
        let t = self.col_table(rc)?;
        let pairs = args.len().saturating_sub(1) / 2;
        // a constant is looked up as the column stores texts (Desktop 2.161.732.0:
        // `LOOKUPVALUE(Words[N], Words[Word], "ωmega")` found `ωmega` alone), another value by `=`
        let mut search: Vec<(ColId, V, bool)> = Vec::with_capacity(pairs);
        for k in 0..pairs {
            let c = self.col_arg(need(args, 1 + 2 * k, f)?, s.rc, f)?;
            if self.col_table(c)? != t {
                return unsupported("LOOKUPVALUE() with a search column of another table");
            }
            let e = need(args, 2 + 2 * k, f)?;
            let v = self.scalar(e, s)?;
            let stored = self.imported_col(c) && self.is_constant(e, t, s)?;
            search.push((c, v, stored));
        }
        let alternate = args
            .len()
            .is_multiple_of(2)
            .then(|| arg(args, args.len().saturating_sub(1)))
            .flatten();
        let result = self.col(rc)?;
        let mut rows = match self.looked_up(t, &search)? {
            Some(rows) => rows,
            None => self.rows_that_hold(t, &search)?,
        };
        let removed = self.lookup_removes(s.fc, t, need(args, 0, f)?.span());
        if !removed.is_empty() {
            let removed: Vec<&Expr> = removed.iter().collect();
            let fc = self.calc_ctx_with(&removed, Vec::new(), s)?;
            if let Some(shown) = self.mask(&fc, t)? {
                rows.retain(|r| shown.get(*r as usize).copied().unwrap_or(false));
            }
        }
        let mut found: Option<u32> = None;
        let mut several = false;
        for row in rows {
            let code = result.codes.get(row as usize).unwrap_or(0);
            match found {
                None => found = Some(code),
                Some(f0) if f0 != code => several = true,
                Some(_) => {}
            }
        }
        match (found, several, alternate) {
            (Some(code), false, _) => self.value_of_code(rc, code),
            (None, _, Some(a)) | (Some(_), true, Some(a)) => self.scalar(a, s),
            (None, _, None) => Ok(V::Blank),
            (Some(_), true, None) => {
                dax_error("a table of multiple values was supplied where a single value was expected")
            }
        }
    }
}
