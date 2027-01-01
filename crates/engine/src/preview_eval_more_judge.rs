//! The rarer functions of the judge of the tests
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::FKind;
use super::super::Scope;
use super::super::TCol;
use super::super::Tab;
use super::super::lineage_at;
use super::super::need;
use super::super::place_of;
use super::super::strictly_equal;
use super::super::visible;
use super::*;
use bicraft_model::NameCase;

/// Scalar functions this module evaluates.
pub(in crate::preview::general) fn handles(up: &str) -> bool {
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

/// `AVERAGEA`, `MAXA` or `MINA` of the values of a column.
pub(in crate::preview::general) fn of_every_value(up: &str, vals: &[V]) -> Result<V, Fail> {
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
            n => V::Num(super::super::real_sum(xs.iter().map(|x| (*x, 1))) / n as f64),
        });
    }
    let best = xs.into_iter().reduce(|a, x| {
        if up == "MAXA" {
            super::super::most_of(a, x)
        } else {
            a.min(x)
        }
    });
    Ok(best.map_or(V::Blank, V::Num))
}

/// The places of `n` values in their order, from the last where `last`.
pub(in crate::preview::general) fn in_order(
    lang: super::super::TextOrder,
    n: usize,
    last: bool,
    value: impl Fn(usize) -> V,
) -> Vec<usize> {
    let mut out: Vec<usize> = (0..n).collect();
    out.sort_by(|a, b| super::super::tables::sort_cmp(lang, &value(*a), &value(*b)));
    if last {
        out.reverse();
    }
    out
}

impl Engine<'_, '_> {
    /// Values of column `c` on the rows of its table visible in `fc` (one per row).
    pub(in crate::preview::general) fn column_values(&mut self, c: ColId, fc: &FCtx) -> Result<Vec<V>, Fail> {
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

    /// The values of a column (`col_fn`) or of an iterator's expression.
    pub(in crate::preview::general) fn values_of(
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
    pub(in crate::preview::general) fn direct_filters(fc: &FCtx, c: ColId) -> FCtx {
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
    pub(in crate::preview::general) fn crossfiltered(&self, fc: &FCtx, t: TabId) -> bool {
        self.reaches(fc, fc.filters.iter().map(|f| f.table).collect(), t)
    }

    /// `FIRSTNONBLANK` / `LASTNONBLANK`: the first (last) value of a column for which the
    /// expression is not blank, with that expression's value; so do `FIRSTNONBLANKVALUE` and
    /// `LASTNONBLANKVALUE`.
    pub(in crate::preview::general) fn non_blank(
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
        let cols = std::sync::Arc::new(vec![TCol::of(c)]);
        for i in in_order(self.lang, codes.len(), up.starts_with("LAST"), value) {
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
    pub(in crate::preview::general) fn non_blank_of_table(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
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
        for i in in_order(self.lang, vals.len(), up.starts_with("LAST"), value) {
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
        Ok(Tab::tuples(col.to_vec(), Vec::new()))
    }

    /// `ALLEXCEPT` read as a table: "a table with all filters removed except for the filters on the
    /// specified columns" (Learn, ALLEXCEPT). Whether it then holds the blank row of the unmatched
    /// facts, as `ALL` does, the page does not say.
    pub(in crate::preview::general) fn all_except(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Tab, Fail> {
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

    /// Table functions of this module: `ALLEXCEPT`, `FILTERS`, `FIRSTNONBLANK`, `LASTNONBLANK`,
    /// `RELATEDTABLE`.
    pub(in crate::preview::general) fn more_table(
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

    pub(in crate::preview::general) fn more_function(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
        match up {
            "LOOKUPVALUE" => self.lookupvalue(args, s),
            // an evaluation error with the given text (caught by IFERROR and ISERROR)
            "ERROR" => {
                let text = super::super::text_of(&self.scalar(need(args, 0, up)?, s)?);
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
                                .position(|x| x.lin.is_none() && self.tcol_name(x).same_name(name))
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
                            super::super::same_value(&cell, v, &keys, true)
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
                            super::super::same_value(a, b, &keys, true).unwrap_or(false)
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
                    Some(e) => match super::super::keyword(e).as_deref() {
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
                let vals = self.values_of(up, args, s, iterator)?;
                of_listed(up, &vals, iterator, || {
                    let ki = if iterator { 2 } else { 1 };
                    Ok(num(&self.scalar(need(args, ki, up)?, s)?)?.unwrap_or(0.0))
                })
            }
        }
    }

    /// The rows of `t` where each column of `search` holds its value, each row read.
    pub(in crate::preview::general) fn rows_that_hold(
        &mut self,
        t: TabId,
        search: &[(ColId, V, bool)],
    ) -> Result<Vec<u32>, Fail> {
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
                    super::super::same_value(&cell, v, &keys, true)?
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

    pub(in crate::preview::general) fn lookupvalue(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<V, Fail> {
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
        let mut rows = self.rows_that_hold(t, &search)?;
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
