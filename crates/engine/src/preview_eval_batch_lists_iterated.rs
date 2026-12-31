//! An iterator over the rows of a table (`SUMX(Sales, Sales[Qty] * Sales[Price])`) in cells that each see several values of a
//! column (`docs/dev/batch-evaluation.md`, "Lists of values"): last year, a year to date, a running total. One scan by the
//! stretches of values that no list tells apart, whose totals are added for each cell, exactly.
//!
//! Role: aggregate row value (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;

use super::super::blocks::iterator_agg;
use super::super::blocks::vectors::{Total, adds};
use super::super::iterx::KPart;
use super::super::linear::column_of;
use super::super::{Agg, ColData, ColId, Engine, Entry, FCtx, Fail, V};
use super::{Lists, Run, Told};
use crate::preview::general::Scope;
use crate::preview::general::tables::sort_cmp;

/// Groups of the scan, whatever the rows.
const FEW_GROUPS: usize = 1 << 16;

/// Rows for each group past these.
const ROWS_A_GROUP: Seam = crate::preview::seam("batch::lists_iterated::ROWS_A_GROUP", 16, 1);

/// Combinations of the values that a product reads, in every group, up to which counting them costs less than the rows.
const FEW_COMBINATIONS: usize = 1 << 16;

/// What the scan made of each group.
enum Made {
    Totals(super::super::blocks::vectors::Totals),
    /// Sums of exact products, and a column they read.
    Terms(Arc<Entry>, ColId, Arc<ColData>),
    /// The least or largest values, numbers all.
    Ends(Vec<V>),
}

/// The groups of a cell added so far.
#[derive(Clone)]
enum Added {
    Rows(Total),
    Terms(super::Total),
    End(V),
}

impl Added {
    fn new(made: &Made) -> Added {
        match made {
            Made::Totals(_) => Added::Rows(Total::NEW),
            Made::Terms(e, ..) => Added::Terms(super::Total::new(&e.acc)),
            Made::Ends(_) => Added::End(V::Blank),
        }
    }
}

impl Engine<'_, '_> {
    /// The iterator `e` in each cell of `cells` under `fc`; `None`: not from one scan.
    pub(in crate::preview::general) fn listed_iterator(
        &mut self,
        e: &Expr,
        s: &Scope,
        fc: &FCtx,
        cells: &Told<'_>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let (Expr::Call { name, args, .. }, [(last, of)]) = (e, cells.lists.as_slice()) else {
            return Ok(None);
        };
        let f = name.to_ascii_uppercase();
        let Some(agg) = iterator_agg(&f) else {
            return Ok(None);
        };
        let listed = self.listed_args(&f, args, s);
        let (env, args) = listed.as_ref().map_or((s.env, args), |(env, args)| (env, args));
        let [Some(src), Some(body)] = args.as_slice() else {
            return Ok(None);
        };
        let inner = Scope {
            fc,
            env,
            rc: &[],
            ..*s
        };
        let Some(it) = self.block_iterator((src, body), (agg, None), &inner)? else {
            return Ok(None);
        };
        // (a value read in the filter context: another in each cell)
        if it.contextual() {
            return Ok(None);
        }
        let (t, n) = (it.t, self.rows(it.t)?);
        // (a row of several values of the list would be added several times)
        if self.group_lut(fc, t, last.col)?.is_none() {
            return Ok(None);
        }
        let mut fc = fc.child();
        if let Some(few) = self.few_listed(last, of)? {
            fc.filters.push(few);
        }
        let Some(stretches) = last.stretches(of.iter().copied(), true) else {
            return Ok(None);
        };
        // the columns that tell the rows apart, the list's last
        let reach = self.reach(&fc, t)?;
        let mut parts: Vec<KPart> = Vec::with_capacity(cells.by.len().saturating_add(1));
        let mut at = Vec::with_capacity(cells.by.len());
        for (i, g) in cells.by.iter().enumerate() {
            // (a filter that does not reach the table changes nothing in it)
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(&fc, t, *g)? else {
                return Ok(None);
            };
            at.push((i, l.card.max(1)));
            parts.push((*g, l));
        }
        let Some(l) = self.group_lut(&fc, t, last.col)? else {
            return Ok(None);
        };
        let l = l.numbered_by(&stretches.of_code);
        let width = l.card.max(1);
        parts.push((last.col, l));
        let groups = at.iter().fold(width, |all, (_, card)| all.saturating_mul(*card));
        if groups > (n / ROWS_A_GROUP.get()).max(FEW_GROUPS) {
            return Ok(None);
        }
        let Some(st) = self.cells_over(t, &fc, &[])? else {
            return Ok(None);
        };
        let p = self.pred(&st.rows.context(&fc), t)?;
        // (of all the rows of the table: a condition on them is the vectors')
        let terms = match (src, adds(agg)) {
            (Expr::Name { .. }, true) => {
                let inner = Scope { fc: &fc, ..inner };
                self.linear_terms(body, t, &inner, &fc, 0)?
            }
            _ => None,
        };
        let most = (n / ROWS_A_GROUP.get()).min(FEW_COMBINATIONS);
        let mut few = None;
        if let Some(terms) = terms
            && let Some(c) = column_of(&terms)
            && self.terms_are_few(&terms, t, &fc, &parts, most)?
            && let Some(e) = self.terms_entry(agg, &terms, &st.rows, &fc, &parts)?
            && e.by.is_none()
        {
            few = Some(Made::Terms(e, c, self.col(c)?));
            #[cfg(test)]
            COUNTED.with(|n| n.set(n.get().saturating_add(1)));
        }
        let made = if few.is_some() {
            few
        } else if adds(agg) {
            self.trace_scanned(n);
            self.totals_by_vectors(agg, &it, p.as_ref(), (&parts, groups))?
                .map(Made::Totals)
        } else {
            let ends = self.cells_by_blocks(agg, &it, p, &parts)?;
            // (of texts that are equal the first row's is told, which the groups do not know)
            let numbers = |v: &V| match v {
                V::Num(x) => !x.is_nan(),
                V::Blank | V::Cur(_) => true,
                _ => false,
            };
            ends.filter(|v| v.iter().all(numbers)).map(Made::Ends)
        };
        let Some(made) = made else {
            return Ok(None);
        };
        let first = |combo: &[u32]| {
            at.iter().try_fold(0usize, |g, (i, card)| {
                let code = *combo.get(*i)? as usize;
                (code < *card).then(|| g.saturating_mul(*card).saturating_add(code))
            })
        };
        let made = self.of_stretches((agg, &made), cells, (&stretches.lists, width), &first)?;
        #[cfg(test)]
        if made.is_some() {
            LISTED.with(|n| n.set(n.get().saturating_add(1)));
        }
        Ok(made)
    }

    /// The groups `made` of each cell of `cells` together: those of the stretches of its list, `width` for each number that
    /// `first` gives the combination it is told by. `None`: a value that the scan does not know the kind of.
    fn of_stretches(
        &mut self,
        (agg, made): (Agg, &Made),
        cells: &Told<'_>,
        (lists, width): (&Lists, usize),
        first: &dyn Fn(&[u32]) -> Option<usize>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some((_, of)) = cells.lists.first() else {
            return Ok(None);
        };
        let at = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
        let runs_of = |i: usize| lists.runs_of(at(of, i) as usize);
        // the cells of one combination together, those that start alike and go further next to one another
        let mut order: Vec<(u32, Run, usize)> = (0..cells.own.len())
            .map(|i| {
                (
                    at(&cells.own, i),
                    runs_of(i).first().copied().unwrap_or((0, 0)),
                    i,
                )
            })
            .collect();
        order.sort_unstable();
        let mut out = vec![V::Blank; cells.own.len()];
        for of_one in order.chunk_by(|a, b| a.0 == b.0) {
            let own = of_one.first().map_or(0, |x| x.0 as usize);
            let Some(base) = first(cells.combos.get(own).unwrap_or_default()) else {
                continue;
            };
            // (the code of a stretch is one more than its place)
            let group = |place: u32| {
                base.saturating_mul(width)
                    .saturating_add(place as usize)
                    .saturating_add(1)
            };
            let mut grown: Option<(Run, Added)> = None;
            for (.., i) in of_one {
                let runs = runs_of(*i);
                let (done, mut added) = match (runs, grown.take()) {
                    ([r], Some((run, added))) if run.0 == r.0 && run.1 <= r.1 => (run.1, added),
                    _ => (0, Added::new(made)),
                };
                for r in runs {
                    let places = r.0.max(done)..r.1;
                    self.tick(places.len())?;
                    for g in places.map(group) {
                        match (&mut added, made) {
                            (Added::Rows(sum), Made::Totals(t)) => sum.merge(&t.cell(g)),
                            (Added::Terms(sum), Made::Terms(e, ..)) => sum.add(agg, &e.acc, g),
                            (Added::End(end), Made::Ends(v)) => {
                                let Some(v) = v.get(g).filter(|v| !v.is_blank()) else {
                                    continue;
                                };
                                let by = sort_cmp(self.lang, v, end);
                                if end.is_blank() || if agg == Agg::Min { by.is_lt() } else { by.is_gt() } {
                                    *end = v.clone();
                                }
                            }
                            _ => {}
                        }
                    }
                }
                let value = match (&added, made) {
                    (Added::Rows(sum), Made::Totals(t)) => t.value(sum, agg),
                    (Added::Terms(sum), Made::Terms(e, c, d)) => {
                        Some(self.total_value(sum, agg, *c, d, &e.acc)?)
                    }
                    (Added::End(end), _) => Some(end.clone()),
                    _ => None,
                };
                let Some(value) = value else {
                    return Ok(None);
                };
                if let Some(slot) = out.get_mut(*i) {
                    *slot = value;
                }
                grown = match runs {
                    [r] => Some((*r, added)),
                    _ => None,
                };
            }
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
thread_local! {
    /// How many iterators were answered so.
    pub(in crate::preview::general) static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many of them from the combinations of their values.
    pub(in crate::preview::general) static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
