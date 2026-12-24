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
//!   the context (ascending), with that value as row context (a measure sees it as a filter).

use std::collections::HashSet;

use bicraft_dax::ast::Expr;

use super::super::{Fail, number_order};
use super::ranks::InOrder;
use super::{
    ColId, Dir, Engine, FCtx, RowB, Scope, TCol, Tab, TabId, V, arg, dax_error, need, num, place_of,
    strictly_equal, unsupported, whole_median,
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

/// The `k`-th percentile of sorted `xs` (Excel's interpolation); `exclusive`: `.EXC`.
fn percentile(xs: &[f64], k: f64, exclusive: bool) -> Option<f64> {
    let n = xs.len() as f64;
    if xs.is_empty() || !(0.0..=1.0).contains(&k) {
        return None;
    }
    let rank = if exclusive {
        if k < 1.0 / (n + 1.0) || k > n / (n + 1.0) {
            return None;
        }
        k * (n + 1.0) - 1.0
    } else {
        k * (n - 1.0)
    };
    let lo = rank.floor();
    let frac = rank - lo;
    let i = lo as usize;
    let a = *xs.get(i)?;
    let b = xs.get(i.saturating_add(1)).copied().unwrap_or(a);
    Some(a + frac * (b - a))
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
                d.values.get(code as usize).map_or(V::Blank, V::of_cell)
            })
            .collect())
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
    fn crossfiltered(&self, fc: &FCtx, t: TabId) -> bool {
        let mut reached: HashSet<TabId> = fc.filters.iter().map(|f| f.table).collect();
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
    /// expression is not blank, with that expression's value.
    fn non_blank(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<(ColId, V, V)>, Fail> {
        let col = need(args, 0, up)?;
        let c = self.col_arg(col, s.rc, up)?;
        let body = need(args, 1, up)?;
        let fc = if s.rc.is_empty() {
            s.fc.child()
        } else {
            self.transitioned(s.fc, s.rc)?
        };
        let codes = self.values_codes(&fc, c, true)?;
        let d = self.col(c)?;
        let value = |i: usize| {
            let code = codes.get(i).copied().unwrap_or(0);
            d.values.get(code as usize).map_or(V::Blank, V::of_cell)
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
            let r = self.scalar(body, &inner)?;
            if !r.is_blank() {
                return Ok(Some((c, v, r)));
            }
        }
        Ok(None)
    }

    /// Table functions of this module: `FILTERS`, `FIRSTNONBLANK`, `LASTNONBLANK`,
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
                        Ok(c) => match cols.iter().position(|x| x.lin == Some(c)) {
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
                let f = if up.starts_with("FIRST") {
                    "FIRSTNONBLANK"
                } else {
                    "LASTNONBLANK"
                };
                Ok(self.non_blank(f, args, s)?.map_or(V::Blank, |(_, _, r)| r))
            }
            "MAXA" | "MINA" => {
                let vals = self.values_of(up, args, s, false)?;
                if let Some(xs) = big_wholes(&vals) {
                    let best = if up == "MAXA" { xs.last() } else { xs.first() };
                    return Ok(best.map_or(V::Blank, |n| V::whole(*n)));
                }
                let xs = Self::numbers_of(up, &vals, false)?;
                let best = xs.iter().copied().fold(None, |acc: Option<f64>, x| {
                    Some(match acc {
                        None => x,
                        Some(a) if up == "MAXA" => a.max(x),
                        Some(a) => a.min(x),
                    })
                });
                Ok(best.map_or(V::Blank, V::Num))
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
                    return dax_error("RANK.EQ(): the value is not in the column");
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
                if up == "MEDIANX"
                    && let Some(xs) = big_wholes(&vals)
                {
                    let xs: Vec<(i64, u64)> = xs.into_iter().map(|x| (x, 1)).collect();
                    return Ok(whole_median(&xs, xs.len() as u64));
                }
                let mut xs = Self::numbers_of(up, &vals, iterator)?;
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
                        Ok(V::Num((xs.iter().map(|x| x.ln()).sum::<f64>() / n).exp()))
                    }
                    "AVERAGEA" => Ok(if xs.is_empty() {
                        V::Blank
                    } else {
                        V::Num(xs.iter().sum::<f64>() / n)
                    }),
                    "MEDIANX" | "PERCENTILE.INC" | "PERCENTILE.EXC" | "PERCENTILEX.INC"
                    | "PERCENTILEX.EXC" => {
                        xs.sort_by(|a, b| number_order(*a, *b));
                        if xs.is_empty() {
                            return Ok(V::Blank);
                        }
                        let (k, exclusive) = if up == "MEDIANX" {
                            (0.5, false)
                        } else {
                            let ki = if iterator { 2 } else { 1 };
                            (
                                num(&self.scalar(need(args, ki, up)?, s)?)?.unwrap_or(0.0),
                                up.ends_with("EXC"),
                            )
                        };
                        match percentile(&xs, k, exclusive) {
                            Some(x) => Ok(V::Num(x)),
                            None => dax_error(format!("{up}(): the percentile is out of range")),
                        }
                    }
                    "STDEVX.S" | "STDEVX.P" | "VARX.S" | "VARX.P" => {
                        let population = up.ends_with('P');
                        if xs.len() < if population { 1 } else { 2 } {
                            return Ok(V::Blank);
                        }
                        let mean = xs.iter().sum::<f64>() / n;
                        let ss: f64 = xs.iter().map(|x| (x - mean) * (x - mean)).sum();
                        let var = ss / if population { n } else { n - 1.0 };
                        Ok(V::Num(if up.starts_with("STDEV") { var.sqrt() } else { var }))
                    }
                    _ => unsupported(format!("{up}() is not evaluated by the preview")),
                }
            }
        }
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
        let keys = self.text_keys();
        let alternate = args
            .len()
            .is_multiple_of(2)
            .then(|| arg(args, args.len().saturating_sub(1)))
            .flatten();
        let n = self.rows(t)?;
        self.tick(n.saturating_mul(search.len().max(1)))?;
        let datas = search
            .iter()
            .map(|(c, _, _)| self.col(*c))
            .collect::<Result<Vec<_>, _>>()?;
        let result = self.col(rc)?;
        let mut found: Option<u32> = None;
        let mut several = false;
        for row in 0..n {
            let mut all = true;
            for (d, (_, v, stored)) in datas.iter().zip(&search) {
                let code = d.codes.get(row).unwrap_or(0);
                let cell = d.values.get(code as usize).map_or(V::Blank, V::of_cell);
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
            if !all {
                continue;
            }
            let code = result.codes.get(row).unwrap_or(0);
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
