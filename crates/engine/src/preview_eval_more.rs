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
use super::{ColId, Dir, Engine, FCtx, RowB, TabId, V, arg, dax_error, num, unsupported, whole_median};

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

/// The values sorted, and as many zeros as there are `blanks` to count, when all are whole numbers and a double may not hold one.
fn big_wholes(vals: &[V], blanks: usize) -> Option<Vec<i64>> {
    if !vals.iter().any(|v| matches!(v, V::Whole(_))) {
        return None;
    }
    let mut xs = vals
        .iter()
        .filter(|v| !v.is_blank())
        .map(V::as_whole)
        .collect::<Option<Vec<i64>>>()?;
    xs.extend(std::iter::repeat_n(0, blanks));
    xs.sort_unstable();
    Some(xs)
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

/// The statistic `up` of the values `vals` of an `iterator`'s expression, or of a column; `nth`: the percentile asked.
pub(super) fn of_listed(
    up: &str,
    vals: &[V],
    iterator: bool,
    nth: impl FnOnce() -> Result<f64, Fail>,
) -> Result<V, Fail> {
    // (`MEDIANX` takes a blank for 0 among numbers; `MEDIAN` leaves it out)
    let blanks = match up == "MEDIANX" && iterator && vals.iter().any(|v| !v.is_blank()) {
        true => vals.iter().filter(|v| v.is_blank()).count(),
        false => 0,
    };
    if up.starts_with("MEDIAN")
        && let Some(xs) = big_wholes(vals, blanks)
    {
        let xs: Vec<(i64, u64)> = xs.into_iter().map(|x| (x, 1)).collect();
        return Ok(whole_median(&xs, xs.len() as u64));
    }
    if let Some(v) = amounts_spread(up, vals.iter()) {
        return Ok(v);
    }
    let mut xs = numbers_of(up, vals, iterator)?;
    xs.extend(std::iter::repeat_n(0.0, blanks));
    match up {
        "MEDIAN" | "MEDIANX" | "PERCENTILE.INC" | "PERCENTILE.EXC" | "PERCENTILEX.INC"
        | "PERCENTILEX.EXC" => {
            xs.sort_by(|a, b| number_order(*a, *b));
            if xs.is_empty() {
                return Ok(V::Blank);
            }
            let k = if up.starts_with("MEDIAN") { 0.5 } else { nth()? };
            match Nth::new(up, k).of_sorted(&xs) {
                Some(x) => Ok(V::Num(x)),
                None => dax_error(format!("{up}(): the percentile is out of range")),
            }
        }
        _ => statistic(up, &xs),
    }
}

impl Engine<'_, '_> {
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
}

#[cfg(test)]
#[path = "preview_eval_more_judge.rs"]
mod judge;
#[cfg(test)]
pub(in crate::preview::general) use judge::handles;
