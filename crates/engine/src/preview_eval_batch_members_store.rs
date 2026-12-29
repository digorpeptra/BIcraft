//! The members in sets that the cells of a frame see, counted for every cell at once (`docs/batch-evaluation.md`, "Members of a
//! period"): those of the cell and not of the days before it, those of both, those whose own number is within the cell's
//! limits. One distinct count by the stretches of days that some cell tells apart holds, for each, the members met there;
//! the sets are unions of these, taken together word by word ([`scan::membersets`]).
//!
//! Role: count value cell (fast-path)

use bicraft_env::seams::Seam;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_scan::pool::Looking as _;

use super::super::{Acc, Agg, ColId, Engine, FCtx, Fail, V, VecPlan, rel_key, scan};
use super::{Lists, Run, Runs};
use crate::preview::{currency, whole};
use scan::membersets::{Every, Groups, SetOf, Step, Within};

/// The members of a column that each cell sees: under `base`, the values it has of the columns `by`, and a list of a column's.
pub(in crate::preview::general) struct Seen {
    pub(in crate::preview::general) base: FCtx,
    pub(in crate::preview::general) by: Vec<ColId>,
    /// The code of each of these columns in each cell.
    pub(in crate::preview::general) codes: Vec<Arc<Vec<u32>>>,
    /// The lists, and that of each cell.
    pub(in crate::preview::general) list: Option<(Rc<Lists>, Arc<Vec<u32>>)>,
    /// The cells that see none.
    pub(in crate::preview::general) blind: Option<Vec<bool>>,
}

/// A number for each member, and what it is to be within in each cell, both limits kept.
pub(in crate::preview::general) struct Numbered {
    pub(in crate::preview::general) of: Number,
    pub(in crate::preview::general) limits: Vec<(f64, f64)>,
}

/// Where the number of a member comes from.
pub(in crate::preview::general) enum Number {
    /// By code of the members' column (NaN: within no limits).
    Given(Vec<f64>),
    /// An aggregation of the member's rows under `base`, and under the values the cell has of the columns `by`: a blank is zero.
    Read {
        agg: Agg,
        c: ColId,
        base: Box<FCtx>,
        by: Vec<ColId>,
        codes: Vec<Arc<Vec<u32>>>,
    },
}

/// The number that `x` units of an amount are; infinite: more than a double tells from the next amount.
fn units(x: i128) -> f64 {
    let small = i64::try_from(x).ok().filter(|n| currency::is_small(*n));
    small.map_or(f64::INFINITY, currency::to_f64)
}

/// The numbers of the groups of a scan by members, and by what else tells them.
struct Read {
    plan: VecPlan,
    /// The number at each place, where the groups have the places of theirs.
    at: Vec<f64>,
    /// The column of the members among those grouped by.
    member: usize,
}

impl Read {
    /// The number of each of `card` members, by code, beside the codes `of` of the other columns.
    fn numbers(&self, of: &[u32], card: usize) -> Vec<f64> {
        let entry = &self.plan.entry;
        let mut codes: Vec<u32> = Vec::with_capacity(self.plan.pos.len());
        codes.extend(self.plan.pos.iter().map(|p| of.get(*p).copied().unwrap_or(0)));
        let own = self
            .plan
            .pos
            .iter()
            .position(|p| *p == self.member)
            .unwrap_or(usize::MAX);
        scan::pool::filled(card, |from, out: &mut [f64]| {
            let mut codes = codes.clone();
            for (i, slot) in (from..).zip(out) {
                if let Some(k) = codes.get_mut(own) {
                    *k = u32::try_from(i).unwrap_or(u32::MAX);
                }
                *slot = entry.group(&codes).map_or(0.0, |g| self.number(g));
            }
        })
    }

    #[inline]
    fn number(&self, g: usize) -> f64 {
        match &self.plan.entry.acc {
            Acc::Ranks { min, max, seen, .. } => {
                let of = if self.plan.agg == Agg::Max { max } else { min };
                match (seen.get(g), of.get(g)) {
                    (Some(true), Some(r)) => self.at.get(*r as usize).copied().unwrap_or(0.0),
                    _ => 0.0,
                }
            }
            Acc::Cur(sums) => units(sums.get(g).0),
            Acc::Int(sums) => sums.get(g).0 as f64,
            _ => 0.0,
        }
    }
}

/// Groups of the scans that the cells are made of, together.
const MOST_HELD: Seam = Seam::new("batch::members_store::MOST_HELD", 1 << 24);
/// Places of the lists of the cells, together, past which they are numbered in their order and not read one by one.
const ONE_BY_ONE: Seam = crate::preview::seam("batch::members_store::ONE_BY_ONE", 1 << 24, 1 << 10);

/// Words of members gone through for each row of the table: some of them in the time a row is read. Beyond, the pairs of a cell
/// and a member are fewer.
const WORDS_A_ROW: Seam = Seam::new("batch::members_store::WORDS_A_ROW", 64);

/// Different cells of the filters that the members' numbers have too, at most.
const MOST_APART: Seam = Seam::new("batch::members_store::MOST_APART", 256);

/// Words gone through however few the rows: some tenths of a second on one thread.
const FEW_WORDS: Seam = Seam::new("batch::members_store::FEW_WORDS", 1 << 28);

/// A scan whose groups some of the sets are made of.
struct Scanned {
    plan: VecPlan,
    /// The lists in its own order of the listed column.
    lists: Option<Lists>,
    /// The codes of the listed column follow one another in that order.
    in_turn: bool,
}

/// `of` one after the other, over one order of their column; and which of all the first one of each is.
fn together(of: &[&Rc<Lists>]) -> Option<(Lists, Vec<u32>)> {
    let first = of.first()?;
    let (mut all, mut from): (Runs, Vec<u32>) = ((vec![0], Vec::new()), Vec::with_capacity(of.len()));
    for l in of {
        if l.col != first.col || !Arc::ptr_eq(&l.order, &first.order) {
            return None;
        }
        from.push(u32::try_from(all.0.len().checked_sub(1)?).ok()?);
        for k in 0..l.len() {
            all.1.extend(l.runs_of(k));
            all.0.push(u32::try_from(all.1.len()).ok()?);
        }
    }
    Some((Lists::new(first.col, Arc::clone(&first.order), all), from))
}

impl Engine<'_, '_> {
    /// The number of values of `c` that `steps` leave in each of `n` cells, of the sets `seen` and of the values whose numbers are
    /// within limits; `c` is a column of the table whose rows are read. `None`: not from scans of this kind, or the pairs of a
    /// cell and a member are fewer than what would be gone through.
    pub(in crate::preview::general) fn counted_sets(
        &mut self,
        c: ColId,
        seen: Vec<Seen>,
        within: Vec<Numbered>,
        steps: &[Step],
        n: usize,
    ) -> Result<Option<Vec<u64>>, Fail> {
        let t = self.col_table(c)?;
        let rows = self.rows(t)?;
        let mut seen = seen;
        self.on_one_axis(&mut seen)?;
        // the sets of one scan together
        let mut keys = Vec::with_capacity(seen.len());
        for s in &seen {
            let mut told = Vec::with_capacity(s.base.filters.len());
            for f in &s.base.filters {
                told.push(self.filter_fp(f)?);
            }
            told.sort_unstable();
            let list = s.list.as_ref().map(|(l, _)| (l.col, Arc::as_ptr(&l.order)));
            keys.push((told, rel_key(&s.base), s.by.clone(), list));
        }
        let mut scans: Vec<Scanned> = Vec::new();
        // (the scan of each set, and the first of its lists there)
        let mut places = vec![(0usize, 0u32); seen.len()];
        for (i, key) in keys.iter().enumerate() {
            if keys.iter().position(|k| k == key) != Some(i) {
                continue;
            }
            let own: Vec<usize> = (i..keys.len()).filter(|j| keys.get(*j) == Some(key)).collect();
            let of: Vec<&Seen> = own.iter().filter_map(|j| seen.get(*j)).collect();
            let Some((made, from)) = self.members_scanned(c, &of)? else {
                return Ok(None);
            };
            for (j, from) in own.iter().zip(from) {
                if let Some(p) = places.get_mut(*j) {
                    *p = (scans.len(), from);
                }
            }
            scans.push(made);
        }
        // the groups of each cell
        let mut sets = Vec::with_capacity(seen.len());
        let mut card = 0usize;
        let mut ids = None;
        for (s, (k, from)) in seen.iter().zip(&places) {
            let Some(at) = scans.get(*k) else { return Ok(None) };
            let (of, own, by_id) = match &at.plan.entry.acc {
                Acc::Distinct(d) => (Groups::Bits(d), d.card, d.ids),
                Acc::Sparse(d) => (Groups::Lists(d), d.card, d.ids),
                _ => return Ok(None),
            };
            // (one number for a member in all of them)
            if *ids.get_or_insert(by_id) != by_id {
                return Ok(None);
            }
            card = card.max(own);
            let Some((first, held)) = groups_of(s, at, *from, n) else {
                return Ok(None);
            };
            sets.push(SetOf { of, first, held });
        }
        let Some(plan) = scans.first().map(|s| &s.plan) else {
            return Ok(None);
        };
        let lut = match ids {
            Some(true) => match plan.d.codes.as_packed() {
                Some(p) => Some(p.lut()),
                None => return Ok(None),
            },
            _ => None,
        };
        let by_id = |of: Vec<f64>| match lut {
            None => of,
            // (the first is the blank's)
            Some(lut) => {
                let code = |id: usize| match id {
                    0 => 0,
                    id => lut.get(id).map_or(usize::MAX, |c| *c as usize),
                };
                scan::pool::table(lut.len(), |id| of.get(code(id)).copied().unwrap_or(f64::NAN))
            }
        };
        // the numbers, and what tells the cells that have others apart
        let members = self.col(c)?.values.len();
        let mut apart: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut read: Vec<(Option<Read>, Vec<usize>)> = Vec::with_capacity(within.len());
        let mut ready: Vec<Within> = Vec::with_capacity(within.len());
        let mut width = 0usize;
        for w in within {
            let (of, numbers) = match w.of {
                Number::Given(of) => ((None, Vec::new()), by_id(of)),
                Number::Read {
                    agg,
                    c: summed,
                    base,
                    mut by,
                    codes,
                } => {
                    let own: Vec<usize> = (width..).take(by.len()).collect();
                    width = width.saturating_add(by.len());
                    for (i, cell) in apart.iter_mut().enumerate() {
                        cell.extend(codes.iter().map(|k| k.get(i).copied().unwrap_or(0)));
                    }
                    by.push(c);
                    match self.numbers_read((agg, summed), &base, &by)? {
                        Some(read) => ((Some(read), own), Vec::new()),
                        None => return Ok(None),
                    }
                }
            };
            read.push(of);
            ready.push(Within {
                numbers,
                limits: w.limits,
            });
        }
        let mut parts: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
        for order in orders(&seen, &sets, &ready, n) {
            // (the cells that share the members' numbers together, in the order that goes through the fewest words)
            let mut of: std::collections::BTreeMap<&[u32], Vec<u32>> = std::collections::BTreeMap::new();
            for i in order {
                let key = apart.get(i as usize).map_or(&[][..], Vec::as_slice);
                of.entry(key).or_default().push(i);
            }
            if of.len() > MOST_APART.get() {
                return Ok(None);
            }
            let made: Vec<(Vec<u32>, Vec<u32>)> = of.into_iter().map(|(k, v)| (k.to_vec(), v)).collect();
            let words = |parts: &[(Vec<u32>, Vec<u32>)]| {
                let each = parts
                    .iter()
                    .map(|(_, own)| scan::membersets::words(&sets, &ready, steps, own, card));
                each.fold(0usize, usize::saturating_add)
            };
            if parts.is_empty() || words(&made) < words(&parts) {
                parts = made;
            }
        }
        let words = parts.iter().fold(0usize, |all, (_, own)| {
            all.saturating_add(scan::membersets::words(&sets, &ready, steps, own, card))
        });
        if words > rows.saturating_mul(WORDS_A_ROW.get()).max(FEW_WORDS.get()) {
            return Ok(None);
        }
        self.tick(words / 64)?;
        #[cfg(test)]
        WORDS.with(|n| n.set(words));
        let bytes = card.saturating_mul(ready.len()).saturating_mul(12);
        let _held = self.charge_bytes(
            &move || format!("the members of {n} cells"),
            bytes.saturating_add(n.saturating_mul(8)),
        )?;
        let mut all = vec![0u64; n];
        for (key, own) in &parts {
            for ((read, at), w) in read.iter().zip(&mut ready) {
                if let Some(read) = read {
                    let of: Vec<u32> = at.iter().map(|k| key.get(*k).copied().unwrap_or(0)).collect();
                    w.numbers = by_id(read.numbers(&of, members));
                }
            }
            let Some(made) = scan::membersets::count(&sets, &ready, steps, own, card) else {
                return Ok(None);
            };
            // (a cell is in one part)
            for i in own {
                if let (Some(slot), Some(k)) = (all.get_mut(*i as usize), made.get(*i as usize)) {
                    *slot = *k;
                }
            }
        }
        Ok(Some(all))
    }

    /// `agg(c)` of the rows of each member of the last of `by`, beside the codes of the others, as numbers: `None`: values that are
    /// no numbers a double holds, or a scan that holds something else.
    fn numbers_read(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        by: &[ColId],
    ) -> Result<Option<Read>, Fail> {
        let Some(plan) = self.vector_plan(agg, c, base, by)? else {
            return Ok(None);
        };
        let member = by.len().saturating_sub(1);
        if plan.pos.len() != by.len() {
            return Ok(None);
        }
        let past = |x: f64| !x.is_finite() || whole::is_past(x);
        let at = match (&plan.entry.acc, agg) {
            (
                Acc::Ranks {
                    min,
                    max,
                    seen,
                    order,
                },
                Agg::Min | Agg::Max,
            ) => {
                let of = if agg == Agg::Max { max } else { min };
                let last = of.iter().zip(seen).filter(|(_, s)| **s).map(|(r, _)| *r).max();
                let places = last.map_or(0, |r| r.saturating_add(1));
                self.tick(places as usize)?;
                let mut at = Vec::with_capacity(places as usize);
                for r in 0..places {
                    let code = self.code_of_rank(&plan.d, order.as_ref(), r);
                    at.push(match V::of_code(&plan.d.values, code) {
                        // (the first place is the blank's)
                        V::Blank => 0.0,
                        V::Num(x) | V::Date(x) if !past(x) => x,
                        V::Cur(x) if currency::is_small(x) => currency::to_f64(x),
                        _ => return Ok(None),
                    });
                }
                at
            }
            (Acc::Cur(sums), Agg::Sum) => match sums.iter().any(|(x, _)| past(units(x))) {
                true => return Ok(None),
                false => Vec::new(),
            },
            (Acc::Int(sums), Agg::Sum) => match sums.iter().any(|(x, _)| past(x as f64)) {
                true => return Ok(None),
                false => Vec::new(),
            },
            _ => return Ok(None),
        };
        Ok(Some(Read { plan, at, member }))
    }

    /// [`Number::Read`] of the members of `of` alone, by code.
    pub(in crate::preview::general) fn numbers_of_members(
        &mut self,
        what: (Agg, ColId),
        base: &FCtx,
        of: ColId,
    ) -> Result<Option<Vec<f64>>, Fail> {
        let members = self.col(of)?.values.len();
        let read = self.numbers_read(what, base, &[of])?;
        Ok(read.map(|r| r.numbers(&[], members)))
    }

    /// Where some set is told by lists of the days of a calendar and another by its months, the months are lists of days
    /// too: one scan then serves both.
    fn on_one_axis(&mut self, seen: &mut [Seen]) -> Result<(), Fail> {
        let Some(lists) = seen
            .iter()
            .find_map(|s| s.list.as_ref().map(|(l, _)| Rc::clone(l)))
        else {
            return Ok(());
        };
        let home = self.col_table(lists.col)?;
        if self.unique_col(home)? != Some(lists.col) {
            return Ok(());
        }
        for s in seen.iter_mut().filter(|s| s.list.is_none()) {
            let mut at = None;
            for (i, c) in s.by.iter().enumerate() {
                if self.col_table(*c)? == home {
                    at = match at {
                        None => Some(i),
                        // (two columns of the calendar: left as they are)
                        Some(_) => return Ok(()),
                    };
                }
            }
            let Some(at) = at else { continue };
            let (by, codes) = (s.by.remove(at), s.codes.remove(at));
            let (days, own) = (self.col(lists.col)?, self.col(by)?);
            let mut place = vec![u32::MAX; days.values.len().max(1)];
            for (p, code) in (0u32..).zip(lists.order.iter()).looking() {
                if let Some(slot) = place.get_mut(*code as usize) {
                    *slot = p;
                }
            }
            let of = |d: &super::super::ColData| scan::mapped(d.codes.col(), |c| c);
            // (the rows without a match are under a blank of both)
            let mut pairs: Vec<(u32, u32)> = vec![(0, place.first().copied().unwrap_or(0))];
            for (day, month) in of(&days).into_iter().zip(of(&own)) {
                pairs.push((month, place.get(day as usize).copied().unwrap_or(u32::MAX)));
            }
            pairs.sort_unstable();
            pairs.dedup();
            let (mut first, mut runs): Runs = (vec![0], Vec::new());
            for code in 0..u32::try_from(own.values.len().max(1)).unwrap_or(u32::MAX) {
                let from = pairs.partition_point(|x| x.0 < code);
                let to = pairs.partition_point(|x| x.0 <= code);
                let start = runs.len();
                for (_, p) in pairs.get(from..to).unwrap_or(&[]) {
                    match runs.get_mut(start..).and_then(<[Run]>::last_mut) {
                        Some(last) if last.1 == *p => last.1 = p.saturating_add(1),
                        _ => runs.push((*p, p.saturating_add(1))),
                    }
                }
                first.push(u32::try_from(runs.len()).unwrap_or(u32::MAX));
            }
            let made = Lists::new(lists.col, Arc::clone(&lists.order), (first, runs));
            s.list = Some((Rc::new(made), codes));
        }
        Ok(())
    }

    /// The scan that the sets `of`, alike but for their lists, are made of, and the first of the lists of each there.
    fn members_scanned(&mut self, c: ColId, of: &[&Seen]) -> Result<Option<(Scanned, Vec<u32>)>, Fail> {
        let Some(first) = of.first() else {
            return Ok(None);
        };
        let lists: Vec<&Rc<Lists>> = of
            .iter()
            .filter_map(|s| s.list.as_ref().map(|(l, _)| l))
            .collect();
        if lists.is_empty() {
            let plan = self.vector_plan(Agg::Distinct, c, &first.base, &first.by)?;
            return Ok(plan.map(|plan| {
                let lists = None;
                (
                    Scanned {
                        plan,
                        lists,
                        in_turn: false,
                    },
                    vec![0; of.len()],
                )
            }));
        }
        let Some((all, from)) = together(&lists) else {
            return Ok(None);
        };
        let t = self.col_table(c)?;
        let mut fc = first.base.child();
        // (a row of several of the listed values would be in several groups, which a set does not mind; the scan does)
        if self.group_lut(&fc, t, all.col)?.is_none() {
            return Ok(None);
        }
        let used = of
            .iter()
            .zip(&from)
            .filter_map(|(s, from)| Some((s.list.as_ref()?, *from)));
        let used: Vec<u32> = used
            .flat_map(|((_, of), from)| of.iter().map(move |k| k.saturating_add(from)))
            .collect();
        if let Some(f) = self.few_listed(&all, &used)? {
            fc.filters.push(f);
        }
        let mut cols = first.by.clone();
        cols.push(all.col);
        // (places read one by one for each cell are too many past some: numbered in their order, a run of them is one)
        let places = used.iter().map(|k| all.size(*k as usize));
        let many = places.fold(0usize, usize::saturating_add) > ONE_BY_ONE.get();
        let made = match all.stretches(used.iter().copied(), many) {
            Some(s) => self
                .plan_by((Agg::Distinct, c), &fc, &cols, &s.of_code, s.lists.order.len())?
                .map(|plan| (plan.entry.by.is_none(), plan, s.lists)),
            None => self
                .grouped_plan((Agg::Distinct, c), &fc, &cols, false)?
                .map(|plan| (false, plan, all)),
        };
        Ok(made.map(|(in_turn, plan, lists)| {
            let lists = Some(lists);
            let made = Scanned { plan, lists, in_turn };
            (made, from)
        }))
    }
}

/// The groups of the scan `at` that each of `n` cells sees, one cell after the other, and where those of each begin. `None`: too many, or
/// the scan is not by the listed column.
fn groups_of(s: &Seen, at: &Scanned, from: u32, n: usize) -> Option<(Vec<u32>, Vec<Every>)> {
    let (plan, listed) = (&at.plan, s.by.len());
    let (mut first, mut held) = (Vec::with_capacity(n.saturating_add(1)), Vec::<Every>::new());
    first.push(0);
    let which = plan.pos.iter().position(|p| *p == listed);
    if at.lists.is_some() && which.is_none() {
        return None;
    }
    let group = |codes: &[u32]| plan.entry.group(codes).and_then(|g| u32::try_from(g).ok());
    // (days up to the last are taken from the last: the next cell's go on from these)
    let last = at.lists.as_ref().map_or(0, |l| l.order.len());
    let to_last = |runs: &[Run]| matches!(runs, [(a, b)] if *a > 0 && *b as usize == last);
    let mut codes = vec![0u32; plan.pos.len()];
    let mut work = 0usize;
    for i in (0..n).looking() {
        for (slot, p) in codes.iter_mut().zip(&plan.pos) {
            *slot = s.codes.get(*p).and_then(|k| k.get(i)).copied().unwrap_or(0);
        }
        let blind = s.blind.as_ref().and_then(|b| b.get(i)) == Some(&true);
        let one = |g: u32| Every {
            first: g,
            step: 0,
            count: 1,
        };
        match (&at.lists, &s.list, which) {
            _ if blind => {}
            (Some(lists), Some((_, of)), Some(which)) => {
                let runs = lists.runs_of(of.get(i).copied()?.saturating_add(from) as usize);
                let back = to_last(runs);
                for (a, b) in runs.iter().filter(|r| r.0 < r.1) {
                    let count = b.saturating_sub(*a);
                    let mut at_place = |p: u32| -> Option<Option<u32>> {
                        *codes.get_mut(which)? = *lists.order.get(p as usize)?;
                        Some(group(&codes))
                    };
                    if at.in_turn {
                        // (the number of a group is that of its codes as digits: it goes on as they do)
                        let (from, to) = (at_place(*a)??, at_place(b.saturating_sub(1))??);
                        let step = i64::from(to).checked_sub(i64::from(from))?;
                        let step = step.checked_div(i64::from(count.saturating_sub(1))).unwrap_or(0);
                        held.push(match back {
                            true => Every {
                                first: to,
                                step: step.checked_neg()?,
                                count,
                            },
                            false => Every {
                                first: from,
                                step,
                                count,
                            },
                        });
                        continue;
                    }
                    work = work.saturating_add(count as usize);
                    if work > MOST_HELD.get() {
                        return None;
                    }
                    for k in 0..count {
                        let p = match back {
                            true => b.saturating_sub(1).saturating_sub(k),
                            false => a.saturating_add(k),
                        };
                        held.extend(at_place(p)?.map(one));
                    }
                }
            }
            _ => held.extend(group(&codes).map(one)),
        }
        if held.len() > MOST_HELD.get() {
            return None;
        }
        first.push(u32::try_from(held.len()).ok()?);
    }
    Some((first, held))
}

/// Orders to go through the cells in: by the limits they have, and by what they see of the set made of the most groups, so that
/// those of a cell go on from those of the last.
fn orders(seen: &[Seen], sets: &[SetOf<'_>], within: &[Within], n: usize) -> Vec<Vec<u32>> {
    let all: Vec<u32> = (0u32..).take(n).collect();
    let mut out = Vec::with_capacity(2);
    // (of the groups there are, not of the stretches they are told in: all the days after a month are one)
    let groups = |s: &SetOf<'_>| {
        s.held
            .iter()
            .fold(0u64, |n, g| n.saturating_add(u64::from(g.count)))
    };
    let most = seen.iter().zip(sets).max_by_key(|(_, s)| groups(s));
    if let Some((of, set)) = most {
        let key = |i: &u32| {
            let i = *i as usize;
            let own: Vec<u32> = of.codes.iter().map(|k| k.get(i).copied().unwrap_or(0)).collect();
            let at = |i: usize| set.first.get(i).copied().unwrap_or(0);
            let groups = at(i.saturating_add(1)).saturating_sub(at(i));
            let first = set
                .held
                .get(at(i) as usize)
                .map_or((0, 0), |g| (g.first, g.count));
            (own, first, groups)
        };
        let mut by_seen = all.clone();
        by_seen.sort_by_cached_key(key);
        out.push(by_seen);
    }
    if let Some(w) = within.first() {
        let of = |i: &u32| w.limits.get(*i as usize).copied().unwrap_or((0.0, 0.0));
        let mut by_limits = all;
        by_limits.sort_by(|a, b| {
            let (a, b) = (of(a), of(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        out.push(by_limits);
    }
    out
}

#[cfg(test)]
thread_local! {
    /// The words of members gone through for the last sets counted, about.
    pub(in crate::preview::general) static WORDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
