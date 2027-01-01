//! An iterator over the rows of a table (`SUMX(Sales, Sales[Qty] * Sales[Price])`) in cells that each see several values of a
//! column (`docs/dev/engine.md`, "Lists of values"): last year, a year to date, a running total. One scan by the
//! stretches of values that no list tells apart, whose totals are added for each cell, exactly.
//!
//! Role: aggregate row value (fast-path)

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_env::seams::Seam;

use super::super::blocks::vectors::{Total, adds};
use super::super::blocks::weighed::{Together, Weighed};
use super::super::blocks::{Iterated, iterator_agg};
use super::super::iterx::{KPart, Kept};
use super::super::linear::column_of;
use super::super::{Agg, ColData, ColId, Engine, Entry, FCtx, Fail, PredSet, TabId, V};
use super::{Lists, Run, Told};
use crate::preview::general::Scope;
use crate::preview::general::tables::sort_cmp;

/// Groups of the scan, whatever the rows.
const FEW_GROUPS: usize = 1 << 16;

/// Rows for each combination of values that is counted.
const ROWS_A_GROUP: Seam = crate::preview::seam("batch::lists_iterated::ROWS_A_GROUP", 16, 1);

/// Groups of the scan for each row past these, and the bytes one takes.
const GROUPS_A_ROW: Seam = Seam::new("batch::lists_iterated::GROUPS_A_ROW", 2);
const GROUP_BYTES: usize = 96;

/// Groups added for the cells, for each row.
const ADDED_A_ROW: Seam = Seam::new("batch::lists_iterated::ADDED_A_ROW", 4);

/// Combinations of the values that a product reads, in every group, up to which counting them costs less than the rows.
const FEW_COMBINATIONS: usize = 1 << 16;

/// What the scan made of each group.
enum Made {
    Totals(Box<super::super::blocks::vectors::Totals>),
    /// Sums of exact products, and a column they read.
    Terms(Arc<Entry>, ColId, Arc<ColData>),
    /// The values of each combination that rows hold, by their rows.
    Weighed(Weighed),
    /// The least or largest values, numbers all.
    Ends(Vec<V>),
}

/// The groups of a cell added so far.
#[derive(Clone)]
enum Added {
    Rows(Total),
    Terms(super::Total),
    Weighed(Together),
    End(V),
}

impl Added {
    fn new(made: &Made) -> Added {
        match made {
            Made::Totals(_) => Added::Rows(Total::NEW),
            Made::Terms(e, ..) => Added::Terms(super::Total::new(&e.acc)),
            Made::Weighed(_) => Added::Weighed(Together::NEW),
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
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        if cells.lists.is_empty() {
            return Ok(None);
        }
        let f = name.to_ascii_uppercase();
        let Some(agg) = iterator_agg(&f) else {
            return Ok(None);
        };
        let listed = self.listed_args(&f, args, s);
        let (env, args) = listed.as_ref().map_or((s.env, args), |(env, args)| (env, args));
        let [Some(src), Some(body)] = args.as_slice() else {
            return Ok(None);
        };
        let inner = Scope { fc, env, rc: &[] };
        let Some((t, _)) = self.rows_and_condition(src, &inner) else {
            return Ok(None);
        };
        self.listed_rows((agg, t), fc, cells, |eng, fc, rows, p, groups| {
            eng.groups_of_rows(agg, (src, body, t), (&inner, fc), (rows, p), groups)
        })
    }

    /// `agg` of the numbers `of` the rows of `t`, as [`Engine::listed_iterator`] has those of an expression; `whole`: they are
    /// whole numbers by their type.
    pub(in crate::preview::general) fn listed_numbers(
        &mut self,
        (agg, t): (Agg, TabId),
        (of, whole): (bicraft_scan::RealValues, bool),
        fc: &FCtx,
        cells: &Told<'_>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let it = Iterated::of_numbers(t, Arc::new(of), (agg, whole), self.lang);
        self.listed_rows((agg, t), fc, cells, |eng, _, _, p, groups| {
            eng.groups_by_blocks(agg, &it, p, groups)
        })
    }

    /// The groups that `make` gives of the rows of `t`, added for each of `cells` under `fc`: it is given the context, the
    /// rows left and the filters on them, and the columns that tell them apart with how many groups they make.
    fn listed_rows(
        &mut self,
        (agg, t): (Agg, TabId),
        fc: &FCtx,
        cells: &Told<'_>,
        make: impl FnOnce(
            &mut Self,
            &FCtx,
            &Kept,
            Option<PredSet>,
            (&[KPart], usize),
        ) -> Result<Option<Made>, Fail>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let n = self.rows(t)?;
        // (a row of several values of a list would be added several times)
        for (l, _) in &cells.lists {
            if self.group_lut(fc, t, l.col)?.is_none() {
                return Ok(None);
            }
        }
        let mut fc = fc.child();
        let mut stretches = Vec::with_capacity(cells.lists.len());
        for (l, of) in &cells.lists {
            if let Some(few) = self.few_listed(l, of)? {
                fc.filters.push(few);
            }
            let Some(own) = l.stretches(of.iter().copied(), true) else {
                return Ok(None);
            };
            stretches.push((own, of.as_slice()));
        }
        // (the stretches of the last are added one after the other: those of the list that has most of them)
        stretches.sort_by_key(|(l, _)| l.lists.order.len());
        // the columns that tell the rows apart, the lists' last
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
        let mut listed = Vec::with_capacity(stretches.len());
        for (own, of) in &stretches {
            let Some(l) = self.group_lut(&fc, t, own.lists.col)? else {
                return Ok(None);
            };
            let l = l.numbered_by(&own.of_code);
            listed.push((&own.lists, *of, l.card.max(1)));
            parts.push((own.lists.col, l));
        }
        let widths = at.iter().map(|(_, card)| *card).chain(listed.iter().map(|l| l.2));
        let groups = widths.fold(1usize, usize::saturating_mul);
        // (each thread has its own)
        let threads = bicraft_scan::configured_threads().max(1);
        // (as many as rows: a sum for each costs what a row does, where lists of rows join each with the cells that see it)
        if groups > n.saturating_mul(GROUPS_A_ROW.get()).max(FEW_GROUPS)
            || groups.saturating_mul(GROUP_BYTES).saturating_mul(threads) > self.mem.room() / 2
        {
            return Ok(None);
        }
        let Some(adding) = Adding::of(cells, listed, n) else {
            return Ok(None);
        };
        let Some(st) = self.cells_over(t, &fc, &[])? else {
            return Ok(None);
        };
        let p = self.pred(&st.rows.context(&fc), t)?;
        let made = make(self, &fc, &st.rows, p, (&parts, groups))?;
        let Some(made) = made else {
            return Ok(None);
        };
        let first = |combo: &[u32]| {
            at.iter().try_fold(0usize, |g, (i, card)| {
                let code = *combo.get(*i)? as usize;
                (code < *card).then(|| g.saturating_mul(*card).saturating_add(code))
            })
        };
        let made = self.of_stretches((agg, &made), cells, &adding, &first)?;
        #[cfg(test)]
        if made.is_some() {
            LISTED.with(|n| n.set(n.get().saturating_add(1)));
        }
        Ok(made)
    }

    /// The iterator `agg` of `body` over `src`, the rows of `t`, in each group of `parts`: from the sums of its products, from how
    /// often the values it reads come together, or from the rows.
    fn groups_of_rows(
        &mut self,
        agg: Agg,
        (src, body, t): (&Expr, &Expr, TabId),
        (inner, fc): (&Scope, &FCtx),
        (rows, p): (&Kept, Option<PredSet>),
        (parts, groups): (&[KPart], usize),
    ) -> Result<Option<Made>, Fail> {
        let n = rows.n;
        // (of all the rows of the table: a condition on them is the vectors')
        let terms = match (src, adds(agg)) {
            (Expr::Name { .. }, true) => {
                let inner = Scope { fc, ..*inner };
                self.linear_terms(body, t, &inner, fc, 0)?
            }
            _ => None,
        };
        let most = (n / ROWS_A_GROUP.get()).min(FEW_COMBINATIONS);
        let mut few = None;
        if let Some(terms) = terms
            && let Some(c) = column_of(&terms)
            && self.terms_are_few(&terms, t, fc, parts, most)?
            && let Some(e) = self.terms_entry(agg, &terms, rows, fc, parts)?
            && e.by.is_none()
        {
            few = Some(Made::Terms(e, c, self.col(c)?));
        }
        if few.is_none() {
            few = self
                .weighed_cells(
                    agg,
                    (src, body, t),
                    (inner, fc),
                    (parts, groups),
                    (p.as_ref(), most),
                )?
                .map(Made::Weighed);
        }
        #[cfg(test)]
        COUNTED.with(|n| n.set(n.get().saturating_add(usize::from(few.is_some()))));
        let made = if few.is_some() {
            few
        } else {
            let Some(it) = self.block_iterator((src, body), (agg, None), inner)? else {
                return Ok(None);
            };
            // (a value read in the filter context: another in each cell)
            if it.contextual() {
                return Ok(None);
            }
            self.groups_by_blocks(agg, &it, p, (parts, groups))?
        };
        Ok(made)
    }

    /// The iterator `it` in each group of `parts`, from the rows that `p` shows.
    fn groups_by_blocks(
        &mut self,
        agg: Agg,
        it: &Iterated,
        p: Option<PredSet>,
        (parts, groups): (&[KPart], usize),
    ) -> Result<Option<Made>, Fail> {
        if adds(agg) {
            let n = self.rows(it.t)?;
            self.trace_scanned(n);
            let made = self.totals_by_vectors(agg, it, p.as_ref(), (parts, groups))?;
            return Ok(made.map(|t| Made::Totals(Box::new(t))));
        }
        let ends = self.cells_by_blocks(agg, it, p, parts)?;
        // (of texts that are equal the first row's is told, which the groups do not know)
        let numbers = |v: &V| match v {
            V::Num(x) => !x.is_nan(),
            V::Blank | V::Cur(_) => true,
            _ => false,
        };
        Ok(ends.filter(|v| v.iter().all(numbers)).map(Made::Ends))
    }

    /// The groups `made` of each cell of `cells` together, as `adding` goes through them; `first` gives a combination that cells
    /// are told by the number of its groups. `None`: a value that the scan does not know the kind of.
    fn of_stretches(
        &mut self,
        (agg, made): (Agg, &Made),
        cells: &Told<'_>,
        adding: &Adding<'_>,
        first: &dyn Fn(&[u32]) -> Option<usize>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let mut out = vec![V::Blank; cells.own.len()];
        let mut bases = Vec::new();
        for of_one in adding.order.chunk_by(|a, b| a.0 == b.0) {
            let Some((.., cell)) = of_one.first() else {
                continue;
            };
            let own = cells.own.get(*cell).map_or(usize::MAX, |o| *o as usize);
            let Some(base) = first(cells.combos.get(own).unwrap_or_default()) else {
                continue;
            };
            adding.bases(base, *cell, &mut bases);
            let mut grown: Option<(Run, Added)> = None;
            for (.., i) in of_one {
                let runs = adding.runs_of(*i);
                let (done, mut added) = match (runs, grown.take()) {
                    ([r], Some((run, added))) if run.0 == r.0 && run.1 <= r.1 => (run.1, added),
                    _ => (0, Added::new(made)),
                };
                for r in runs {
                    let places = r.0.max(done)..r.1;
                    self.tick(places.len().saturating_mul(bases.len()))?;
                    // (the code of a stretch is one more than its place)
                    let groups = bases.iter().flat_map(|base| {
                        places
                            .clone()
                            .map(|p| base.saturating_add(p as usize).saturating_add(1))
                    });
                    for g in groups {
                        match (&mut added, made) {
                            (Added::Rows(sum), Made::Totals(t)) => sum.merge(&t.cell(g)),
                            (Added::Terms(sum), Made::Terms(e, ..)) => sum.add(agg, &e.acc, g),
                            (Added::Weighed(sum), Made::Weighed(w)) => w.add(sum, g, agg, self),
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
                    (Added::Weighed(sum), Made::Weighed(w)) => w.value(sum, agg),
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

/// The order in which the groups of a scan are added for the cells that see them.
struct Adding<'l> {
    /// The lists that reach the rows as stretches, the one each cell has, and how many groups each makes: the last is the one
    /// whose stretches are added one after the other.
    lists: Vec<(&'l Lists, &'l [u32], usize)>,
    /// The cells: those alike but for their last list have one number and are together, those whose run starts alike and goes
    /// further next to one another.
    order: Vec<(u32, Run, usize)>,
}

impl<'l> Adding<'l> {
    /// `None`: so many groups for the cells that reading `rows` rows for each list costs less.
    fn of(cells: &Told<'_>, lists: Vec<(&'l Lists, &'l [u32], usize)>, rows: usize) -> Option<Adding<'l>> {
        let mut adding = Adding {
            lists,
            order: Vec::with_capacity(cells.own.len()),
        };
        let (_, others) = adding.lists.split_last()?;
        let mut alike: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut order = Vec::with_capacity(cells.own.len());
        for (i, own) in cells.own.iter().enumerate() {
            let number = if others.is_empty() {
                *own
            } else {
                let lists = others.iter().map(|(_, of, _)| of.get(i).copied().unwrap_or(0));
                let key: Vec<u32> = std::iter::once(*own).chain(lists).collect();
                let next = u32::try_from(alike.len()).ok()?;
                *alike.entry(key).or_insert(next)
            };
            let run = adding.runs_of(i).first().copied().unwrap_or((0, 0));
            order.push((number, run, i));
        }
        order.sort_unstable();
        // how many groups are added in all
        let mut all = 0usize;
        for of_one in order.chunk_by(|a, b| a.0 == b.0) {
            let Some((.., cell)) = of_one.first() else {
                continue;
            };
            let bases = others.iter().map(|(l, of, _)| {
                let runs = l.runs_of(of.get(*cell).map_or(usize::MAX, |k| *k as usize));
                runs.iter().map(|r| r.1.abs_diff(r.0) as usize).sum::<usize>()
            });
            let bases = bases.fold(1usize, usize::saturating_mul);
            let mut before: Option<Run> = None;
            for (.., i) in of_one {
                let runs = adding.runs_of(*i);
                let done = match (runs, before) {
                    ([r], Some(run)) if run.0 == r.0 && run.1 <= r.1 => run.1,
                    _ => 0,
                };
                let places = runs.iter().map(|r| r.1.saturating_sub(r.0.max(done)) as usize);
                all = all.saturating_add(places.sum::<usize>().saturating_mul(bases));
                before = match runs {
                    [r] => Some(*r),
                    _ => None,
                };
            }
        }
        if all > rows.saturating_mul(ADDED_A_ROW.get()).max(FEW_GROUPS) {
            return None;
        }
        adding.order = order;
        Some(adding)
    }

    /// The runs of the last list of the cell `i`.
    fn runs_of(&self, i: usize) -> &[Run] {
        let Some((l, of, _)) = self.lists.last() else {
            return &[];
        };
        l.runs_of(of.get(i).map_or(usize::MAX, |k| *k as usize))
    }

    /// The first group of each combination of the stretches that the cell `i` has of every list but the last, whose own
    /// combination is number `base`.
    fn bases(&self, base: usize, i: usize, out: &mut Vec<usize>) {
        out.clear();
        out.push(base);
        let Some((last, others)) = self.lists.split_last() else {
            return;
        };
        for (l, of, width) in others {
            let runs = l.runs_of(of.get(i).map_or(usize::MAX, |k| *k as usize));
            let places = || runs.iter().flat_map(|r| r.0..r.1);
            let next = out.iter().flat_map(|base| {
                places().map(|p| {
                    base.saturating_mul(*width)
                        .saturating_add(p as usize)
                        .saturating_add(1)
                })
            });
            *out = next.collect();
        }
        for base in out {
            *base = base.saturating_mul(last.2);
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many iterators were answered so.
    pub(in crate::preview::general) static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many of them from the combinations of their values.
    pub(in crate::preview::general) static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
