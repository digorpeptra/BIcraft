//! Aggregations of cells that each see several values of a column (`docs/dev/engine.md`, "Lists of values"): the
//! days of a period, the members a filter keeps. One scan by that column and by those the cells are told by, whose
//! groups are added for each cell, exactly: differences of running totals where the sums are exact, else the groups of the list one after another.
//!
//! Role: aggregate column value

use bicraft_env::seams::Seam;
use std::sync::{Arc, OnceLock};

use bicraft_scan::pool::{Looking as _, Once as _};

use super::total::Total;
use super::{Acc, Agg, ColId, Combos, Engine, FCtx, Fail, TabId, V};

#[path = "preview_eval_batch_lists_iterated.rs"]
pub(in crate::preview::general) mod iterated;
#[path = "preview_eval_batch_members_store.rs"]
pub(in crate::preview::general) mod members;

/// Places from the first one up to the second, not included.
pub(in crate::preview::general) type Run = (u32, u32);

/// The first run of each list, and one past the last; then the runs.
pub(in crate::preview::general) type Runs = (Vec<u32>, Vec<Run>);

/// Lists of values of a column, as runs of places in an order of its codes, made when they are first read.
pub(in crate::preview::general) struct Lists {
    pub(in crate::preview::general) col: ColId,
    /// The code at each place.
    pub(in crate::preview::general) order: Arc<Vec<u32>>,
    count: usize,
    runs: OnceLock<Runs>,
    /// The place of each code, once asked for.
    place: OnceLock<Vec<u32>>,
    later: Option<Box<dyn Fn() -> Runs + Send + Sync>>,
}

impl Lists {
    pub(in crate::preview::general) fn new(col: ColId, order: Arc<Vec<u32>>, runs: Runs) -> Lists {
        Lists {
            col,
            order,
            count: runs.0.len().saturating_sub(1),
            runs: OnceLock::from(runs),
            place: OnceLock::new(),
            later: None,
        }
    }

    /// `count` lists that `make` makes when one is read.
    pub(in crate::preview::general) fn later(
        (col, order, count): (ColId, Arc<Vec<u32>>, usize),
        make: impl Fn() -> Runs + Send + Sync + 'static,
    ) -> Lists {
        Lists {
            col,
            order,
            count,
            runs: OnceLock::new(),
            place: OnceLock::new(),
            later: Some(Box::new(make)),
        }
    }

    fn runs(&self) -> &Runs {
        let make = || self.later.as_ref().map(|make| make()).unwrap_or_default();
        self.runs.once(make)
    }

    pub(in crate::preview::general) fn len(&self) -> usize {
        self.count
    }

    pub(in crate::preview::general) fn runs_of(&self, k: usize) -> &[Run] {
        let (first, runs) = self.runs();
        let at = |i: usize| first.get(i).map(|x| *x as usize);
        match (at(k), at(k.saturating_add(1))) {
            (Some(a), Some(b)) => runs.get(a..b).unwrap_or_default(),
            _ => &[],
        }
    }

    /// The codes of list `k`, in the order of the places.
    pub(in crate::preview::general) fn codes(&self, k: usize) -> impl Iterator<Item = u32> + '_ {
        let of = |r: &Run| self.order.get(r.0 as usize..r.1 as usize).unwrap_or_default();
        self.runs_of(k).iter().flat_map(of).copied()
    }

    /// The place of each code in the order.
    fn places(&self) -> &[u32] {
        self.place.once(|| {
            let most = self.order.iter().max().map_or(0, |c| *c as usize);
            let mut place = vec![u32::MAX; most.saturating_add(1)];
            for (p, code) in (0u32..).zip(self.order.iter()).looking() {
                if let Some(slot) = place.get_mut(*code as usize) {
                    *slot = p;
                }
            }
            place
        })
    }

    /// Whether list `k` has the code `c`; without one of them it has not.
    pub(in crate::preview::general) fn holds(&self, k: Option<u32>, c: Option<u32>) -> bool {
        let (Some(k), Some(p)) = (k, c.and_then(|c| self.places().get(c as usize))) else {
            return false;
        };
        let runs = self.runs_of(k as usize);
        let next = runs.get(runs.partition_point(|r| r.1 <= *p));
        next.is_some_and(|r| r.0 <= *p)
    }

    /// The codes that some of the lists `used` have, in the order of the places.
    pub(in crate::preview::general) fn together(&self, of: impl Iterator<Item = u32>) -> Vec<u32> {
        let mut used = vec![false; self.len()];
        for k in of {
            if let Some(u) = used.get_mut(k as usize) {
                *u = true;
            }
        }
        // (where each run begins and ends, then whether a place is within one)
        let mut ends = vec![0i64; self.order.len().saturating_add(1)];
        for (k, _) in used.iter().enumerate().filter(|(_, u)| **u) {
            for r in self.runs_of(k) {
                if let Some(x) = ends.get_mut(r.0 as usize) {
                    *x = x.saturating_add(1);
                }
                if let Some(x) = ends.get_mut(r.1 as usize) {
                    *x = x.saturating_sub(1);
                }
            }
        }
        let mut open = 0i64;
        let mut codes = Vec::new();
        for (code, x) in self.order.iter().zip(&ends).looking() {
            open = open.saturating_add(*x);
            if open > 0 {
                codes.push(*code);
            }
        }
        codes
    }

    /// The stretches of the lists `used`; `None`: they would be no less than half as many as the places, and are not asked for
    /// however `many`.
    fn stretches(&self, used: impl Iterator<Item = u32>, many: bool) -> Option<Stretches> {
        let places = self.order.len();
        let mut seen = vec![false; self.len()];
        // (how many runs begin less how many end at each place, and whether one does)
        let mut ends = vec![(0i64, false); places.saturating_add(1)];
        for k in used {
            if std::mem::replace(seen.get_mut(k as usize)?, true) {
                continue;
            }
            for (a, b) in self.runs_of(k as usize).iter().filter(|r| r.0 < r.1) {
                for (at, by) in [(*a, 1), (*b, -1)] {
                    let slot = ends.get_mut(at as usize)?;
                    *slot = (slot.0.saturating_add(by), true);
                }
            }
        }
        let mut of_code = vec![0u32; places];
        // (how many stretches begin before each place)
        let mut before = Vec::with_capacity(ends.len());
        let (mut open, mut count) = (0i64, 0u32);
        for (place, (by, end)) in ends.iter().enumerate() {
            before.push(count);
            open = open.saturating_add(*by);
            if open > 0 {
                count = count.saturating_add(u32::from(*end));
                *of_code.get_mut(*self.order.get(place)? as usize)? = count;
            }
        }
        if !many && (count as usize).saturating_mul(2) > places {
            return None;
        }
        let at = |p: u32| before.get(p as usize).copied();
        let (first, runs) = self.runs();
        let runs = runs.iter().map(|(a, b)| Some((at(*a)?, at(*b)?)));
        let runs = (first.clone(), runs.collect::<Option<_>>()?);
        Some(Stretches {
            lists: Lists::new(self.col, Arc::new((1..=count).collect()), runs),
            of_code,
        })
    }

    pub(in crate::preview::general) fn size(&self, k: usize) -> usize {
        self.runs_of(k)
            .iter()
            .fold(0usize, |n, r| n.saturating_add(r.1.saturating_sub(r.0) as usize))
    }
}

/// The cells of an aggregation: each a combination of the columns they are told by, and a list of each column
/// that has several values.
pub(in crate::preview::general) struct Told<'l> {
    /// The columns the cells are told by, the combinations met, and that of each cell.
    pub(in crate::preview::general) by: Vec<ColId>,
    pub(in crate::preview::general) combos: Combos,
    pub(in crate::preview::general) own: Vec<u32>,
    /// The lists, and that of each cell.
    pub(in crate::preview::general) lists: Vec<(&'l Lists, Vec<u32>)>,
}

/// The groups of a scan that numbers only the combinations its rows hold, by the combination of the columns besides the
/// listed one, in the order of the places: a cell goes through those there are, not through every place of its lists.
struct ByPlace {
    /// The entries of each combination the cells are told by, and those entries: a place, and its group.
    of: Vec<(u32, u32)>,
    held: Vec<(u32, u32, u32)>,
}

/// Groups looked for by their codes in the time one is listed and sorted.
const LOOKED: Seam = Seam::new("batch::lists_store::LOOKED", 4);

/// Places of a list that each combination looks for in less time than it is numbered.
const FEW_LISTED: Seam = crate::preview::seam("batch::lists_store::FEW_LISTED", 64, 2);

/// Groups of a scan by each listed value that a processor's cache holds: beyond, the values that no list tells apart are put
/// together before the scan ([`Lists::stretches`]).
const CACHED: Seam = crate::preview::seam("batch::lists_store::CACHED", 1 << 16, 8);

/// Rows for each group of a scan by day from which the days nobody asked for yet are kept too.
const DAY_GROUPS: Seam = crate::preview::seam("batch::lists_store::DAY_GROUPS", 16, 1);

/// The places of an order put together where no list begins or ends between them.
struct Stretches {
    /// The lists, their runs being of stretches: the code of each is its number, from 1 on.
    lists: Lists,
    /// The stretch of each code of the column; 0: no list has it.
    of_code: Vec<u32>,
}

impl ByPlace {
    /// `None`: a scan with a group for every combination, cells told by more than two columns, or few places to look at.
    fn of(plan: &super::VecPlan, cells: &Told<'_>, last: &Lists) -> Option<ByPlace> {
        let by = plan.entry.by.as_ref()?;
        // (going through every group costs more than looking for those of a few combinations)
        let looked = cells.combos.len().max(1).saturating_mul(last.order.len());
        if looked < by.groups().saturating_mul(LOOKED.get()) || last.order.len() < FEW_LISTED.get() {
            return None;
        }
        let listed = plan.pos.iter().position(|p| *p == cells.by.len())?;
        // (where the scan has the columns the cells are told by: one that does not reach it is not there)
        let own: Vec<(usize, usize)> = plan
            .pos
            .iter()
            .enumerate()
            .filter(|(k, _)| *k != listed)
            .map(|(k, p)| (k, *p))
            .collect();
        if own.len() > 2 {
            return None;
        }
        let key = |code: &dyn Fn(usize, usize) -> u32| {
            own.iter()
                .fold(0u64, |key, (k, p)| (key << 32) | u64::from(code(*k, *p)))
        };
        let mut numbers: std::collections::HashMap<u64, u32> = std::collections::HashMap::new();
        let mut number_of = Vec::with_capacity(cells.combos.len());
        // (cells that no column tells apart are of one combination, which is not listed)
        for i in (0..cells.combos.len().max(1)).looking() {
            let combo = cells.combos.get(i).unwrap_or_default();
            let next = u32::try_from(numbers.len()).ok()?;
            let key = key(&|_, p| combo.get(p).copied().unwrap_or(0));
            number_of.push(*numbers.entry(key).or_insert(next));
        }
        let place = last.places();
        let mut held: Vec<(u32, u32, u32)> = Vec::new();
        let (mut work, mut codes) = (super::numbered::Work::default(), vec![0u32; by.columns()]);
        for g in (0..by.groups()).looking() {
            by.codes(g, &mut work, &mut codes);
            let at = codes.get(listed).and_then(|c| place.get(*c as usize)).copied();
            let key = key(&|k, _| codes.get(k).copied().unwrap_or(0));
            if let (Some(p), Some(k)) = (at.filter(|p| *p != u32::MAX), numbers.get(&key)) {
                held.push((*k, p, u32::try_from(g).ok()?));
            }
        }
        super::scan::pool::sort(&mut held);
        let from = |k: u32| u32::try_from(held.partition_point(|x| x.0 < k)).unwrap_or(u32::MAX);
        let of = number_of
            .into_iter()
            .looking()
            .map(|k| (from(k), from(k.saturating_add(1))));
        Some(ByPlace {
            of: of.collect(),
            held,
        })
    }

    /// The groups of the combination `own`, each with its place, ascending.
    fn groups(&self, own: usize) -> &[(u32, u32, u32)] {
        let (a, b) = self.of.get(own).copied().unwrap_or((0, 0));
        self.held.get(a as usize..b as usize).unwrap_or_default()
    }
}

impl super::Lut {
    /// The same column, each of its codes read as its number in `of_code`.
    fn numbered_by(&self, of_code: &[u32]) -> Arc<super::Lut> {
        let number = |code: &u32| of_code.get(*code as usize).copied().unwrap_or(0);
        let map: Vec<u32> = match self.map_codes() {
            Some(codes) => codes.iter().map(number).collect(),
            None => of_code.to_vec(),
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(of_code, &mut h);
        let most = of_code.iter().max().map_or(0, |n| *n as usize);
        Arc::new(super::Lut {
            col: self.reads(),
            map: Some(map.into()),
            card: most.saturating_add(1),
            ids: None,
            fp: std::hash::Hasher::finish(&h) | 1,
            one_each: Default::default(),
        })
    }
}

/// Groups gone through for the lists of a combination, for each group there is, from which these are put in a tree.
const TREE: Seam = crate::preview::seam("batch::lists_store::TREE", 4, 1);

/// The least or the greatest rank of any run of groups: a tree of the best of two, whose root is at 1.
struct Ends {
    least: bool,
    /// Ranks turned so that the best is the least; [`Ends::NONE`]: no row.
    nodes: Vec<u64>,
    leaves: usize,
}

impl Ends {
    const NONE: u64 = u64::MAX;

    /// `None`: groups that have no ranks.
    fn of(agg: Agg, acc: &Acc, groups: &[(u32, usize)]) -> Option<Ends> {
        if !matches!(acc, Acc::Ranks { .. }) {
            return None;
        }
        let least = agg == Agg::Min;
        let leaves = groups.len().max(1).next_power_of_two();
        let mut nodes = vec![Ends::NONE; leaves.saturating_mul(2)];
        for ((_, g), slot) in groups.iter().zip(nodes.iter_mut().skip(leaves)) {
            let mut own = Total::new(acc);
            own.add(agg, acc, *g);
            if let Total::Rank(Some(r)) = own {
                *slot = u64::from(if least { r } else { !r });
            }
        }
        for i in (1..leaves).rev() {
            let two = i.saturating_mul(2);
            let best = nodes.get(two..two.saturating_add(2)).and_then(|n| n.iter().min());
            if let (Some(best), Some(slot)) = (best.copied(), nodes.get_mut(i)) {
                *slot = best;
            }
        }
        Some(Ends { least, nodes, leaves })
    }

    /// The best of the groups from `a` up to `b`, or `best`.
    fn over(&self, (a, b): (usize, usize), mut best: u64) -> u64 {
        let (mut l, mut r) = (a.saturating_add(self.leaves), b.saturating_add(self.leaves));
        let at = |i: usize| self.nodes.get(i).copied().unwrap_or(Ends::NONE);
        while l < r {
            if l & 1 == 1 {
                best = best.min(at(l));
                l = l.saturating_add(1);
            }
            if r & 1 == 1 {
                r = r.saturating_sub(1);
                best = best.min(at(r));
            }
            (l, r) = (l >> 1, r >> 1);
        }
        best
    }

    fn total(&self, best: u64) -> Total {
        let rank = u32::try_from(best).ok();
        Total::Rank(rank.map(|r| if self.least { r } else { !r }))
    }
}

impl Engine<'_, '_> {
    /// `agg(c)` under `fc` in each cell of `cells`; `None`: not from one scan.
    pub(in crate::preview::general) fn listed_agg(
        &mut self,
        agg: Agg,
        c: ColId,
        fc: &FCtx,
        cells: &Told<'_>,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(((last, of), more)) = cells.lists.split_last() else {
            return Ok(None);
        };
        let t = self.col_table(c)?;
        let mut cols = cells.by.clone();
        let mut fc = fc.child();
        let mut read = false;
        for (l, of) in &cells.lists {
            // (a row of several values of the list would be added several times)
            if self.group_lut(&fc, t, l.col)?.is_none() {
                return Ok(None);
            }
            cols.push(l.col);
            // (every value of the list's column was read already: no row is)
            if more.is_empty() && self.is_grouped((agg, c), &fc, &cols)? {
                #[cfg(test)]
                READ_BEFORE.with(|n| n.set(n.get().saturating_add(1)));
                read = true;
                continue;
            }
            if let Some(f) = self.few_listed(l, of)? {
                let mut fewer = fc.child();
                fewer.filters.push(f);
                // (each day has a group of its own, for what comes next)
                if more.is_empty() && self.days_kept_whole(c, (l, of), &cols, (&fewer, &fc))? {
                    read = true;
                    continue;
                }
                fc = fewer;
            }
        }
        let many = cells.combos.len().max(1).saturating_mul(last.order.len()) > CACHED.get();
        let stretches = match many && more.is_empty() && !read {
            true => last.stretches(of.iter().copied(), false),
            false => None,
        };
        let by_stretch = match &stretches {
            Some(s) => self.plan_by((agg, c), &fc, &cols, &s.of_code)?,
            None => None,
        };
        let (last, plan) = match (&stretches, by_stretch) {
            (Some(s), Some(plan)) => {
                #[cfg(test)]
                STRETCHED.with(|n| n.set(n.get().saturating_add(1)));
                (&s.lists, plan)
            }
            _ => match self.grouped_plan((agg, c), &fc, &cols, false)? {
                Some(plan) => (*last, plan),
                None => return Ok(None),
            },
        };
        let acc = &plan.entry.acc;
        // (made for each group alone: those of several do not add)
        if matches!(acc, Acc::Values(_) | Acc::Numbers(..)) {
            return Ok(None);
        }
        let exact = more.is_empty()
            && matches!(
                acc,
                Acc::Rows(_) | Acc::Blanks(_) | Acc::Cur(_) | Acc::Int(_) | Acc::Real(..)
            );
        let carried = Total::carries(agg, acc);
        let n = cells.own.len();
        let _held = self.charge_bytes(
            &|| format!("the lists of values of {n} cells"),
            n.saturating_mul(std::mem::size_of::<V>().saturating_add(12))
                .saturating_add(super::scan::pool::sort_bytes::<(u32, Run, u32)>(n)),
        )?;
        let at = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
        // the cells of one combination together, those that start alike and go further next to one another
        let mut order: Vec<(u32, Run, u32)> = (0..n)
            .looking()
            .map(|i| {
                let runs = last.runs_of(at(of, i) as usize);
                let run = runs.first().copied().unwrap_or((0, 0));
                (at(&cells.own, i), run, u32::try_from(i).unwrap_or(u32::MAX))
            })
            .collect();
        super::scan::pool::sort(&mut order);
        let mut out = vec![V::Blank; n];
        let mut combo: Vec<u32> = Vec::with_capacity(cols.len());
        let by_place = match more.is_empty() {
            true => ByPlace::of(&plan, cells, last),
            false => None,
        };
        let _places = self.charge_bytes(
            &|| "the groups of a scan in the order of a list of values".to_string(),
            by_place.as_ref().map_or(0, |b| {
                b.held
                    .len()
                    .saturating_mul(12)
                    .saturating_add(b.of.len().saturating_mul(8))
            }),
        )?;
        // the groups there are, each with its place
        let mut groups: Vec<(u32, usize)> = Vec::new();
        let mut sums: Vec<Total> = Vec::new();
        let mut buf: Vec<usize> = Vec::new();
        for of_one in order.chunk_by(|a, b| a.0 == b.0) {
            let Some((own, ..)) = of_one.first() else { continue };
            combo.clear();
            combo.extend_from_slice(cells.combos.get(*own as usize).unwrap_or_default());
            let width = combo.len();
            let runs_of = |i: u32| last.runs_of(at(of, i as usize) as usize);
            let from = of_one
                .iter()
                .looking()
                .filter_map(|x| runs_of(x.2).first())
                .map(|r| r.0)
                .min();
            let to = of_one
                .iter()
                .looking()
                .filter_map(|x| runs_of(x.2).last())
                .map(|r| r.1)
                .max();
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            let codes = last.order.get(from as usize..to as usize).unwrap_or_default();
            // the lists besides the last tell more columns: the groups are theirs, cell by cell
            if !more.is_empty() {
                for (.., i) in of_one {
                    buf.clear();
                    let mut left: Vec<Vec<u32>> = Vec::with_capacity(more.len());
                    for (l, of) in more {
                        left.push(l.codes(at(of, *i as usize) as usize).collect());
                    }
                    let each = left.iter().fold(1usize, |k, l| k.saturating_mul(l.len()));
                    let own: Vec<u32> = last.codes(at(of, *i as usize) as usize).collect();
                    self.tick(each.saturating_mul(own.len()))?;
                    for mut k in 0..each {
                        combo.truncate(width);
                        for l in &left {
                            let len = l.len().max(1);
                            combo.push(at(l, k.checked_rem(len).unwrap_or(0)));
                            k = k.checked_div(len).unwrap_or(0);
                        }
                        combo.push(0);
                        for code in &own {
                            if let Some(x) = combo.last_mut() {
                                *x = *code;
                            }
                            buf.extend(plan.group_of(&combo));
                        }
                    }
                    let v = self.groups_value(agg, c, &plan, carried, &mut buf)?;
                    if let Some(slot) = out.get_mut(*i as usize) {
                        *slot = v;
                    }
                }
                continue;
            }
            groups.clear();
            match &by_place {
                Some(b) => {
                    let own = b.groups(*own as usize).iter();
                    let within = own.filter(|(_, p, _)| *p >= from && *p < to);
                    groups.extend(within.map(|(_, p, g)| (*p, *g as usize)));
                    self.tick(groups.len().saturating_add(1))?;
                }
                None => {
                    self.tick(codes.len())?;
                    combo.push(0);
                    for (p, code) in (from..).zip(codes).looking() {
                        if let Some(x) = combo.last_mut() {
                            *x = *code;
                        }
                        groups.extend(plan.group_of(&combo).map(|g| (p, g)));
                    }
                }
            }
            // (where the groups from a place on begin: a group for every place, or those there are)
            let every = groups.len() == codes.len();
            let place = |p: u32| match every {
                true => p.saturating_sub(from) as usize,
                false => groups.partition_point(|(x, _)| *x < p),
            };
            if exact {
                sums.clear();
                let mut sum = Total::new(acc);
                sums.push(sum.clone());
                for (_, g) in groups.iter().looking() {
                    sum.add(agg, acc, *g);
                    sums.push(sum.clone());
                }
            }
            // (what a list goes on from is not read again; the others would read theirs whole)
            let mut read = 0usize;
            let mut before: Option<Run> = None;
            let others = if exact { &[][..] } else { of_one };
            for r in others.iter().flat_map(|(.., i)| runs_of(*i)).looking() {
                let on = before.filter(|b| b.0 == r.0 && b.1 <= r.1).map_or(r.0, |b| b.1);
                read = read.saturating_add(r.1.saturating_sub(on) as usize);
                before = Some(*r);
            }
            let ends = match read > groups.len().saturating_mul(TREE.get()) {
                true => Ends::of(agg, acc, &groups),
                false => None,
            };
            let _tree = self.charge_bytes(
                &|| "the least or greatest of the groups of a scan".to_string(),
                ends.as_ref().map_or(0, |e| e.nodes.len().saturating_mul(8)),
            )?;
            // (the values that a wide stretch holds, or their middle, from those of the stretch beside it)
            if !exact && !carried && read > groups.len().saturating_mul(TREE.get()) {
                let mut runs: Vec<(usize, usize)> = Vec::with_capacity(of_one.len());
                let mut alone = true;
                for (.., i) in of_one.iter().looking() {
                    match runs_of(*i) {
                        [] => runs.push((0, 0)),
                        [r] => runs.push((place(r.0), place(r.1))),
                        _ => alone = false,
                    }
                }
                let made = match alone {
                    true => self.held_by_runs(agg, (c, &plan.d), acc, &groups, &runs)?,
                    false => None,
                };
                if let Some(made) = made {
                    for ((.., i), v) in of_one.iter().zip(made) {
                        if let Some(slot) = out.get_mut(*i as usize) {
                            *slot = v;
                        }
                    }
                    continue;
                }
            }
            let mut last_made: Option<(Run, V)> = None;
            let mut grown: Option<(Run, Total)> = None;
            for (.., i) in of_one.iter().looking() {
                let runs = runs_of(*i);
                if let ([r], Some((run, v))) = (runs, &last_made)
                    && r == run
                {
                    if let Some(slot) = out.get_mut(*i as usize) {
                        *slot = v.clone();
                    }
                    continue;
                }
                let v = if exact {
                    let mut sum = Total::new(acc);
                    for r in runs {
                        if let (Some(a), Some(b)) = (sums.get(place(r.0)), sums.get(place(r.1))) {
                            sum.add_between(a, b);
                        }
                    }
                    self.total_value(&sum, agg, c, &plan.d, acc)?
                } else if let Some(ends) = &ends {
                    #[cfg(test)]
                    TREES.with(|n| n.set(n.get().saturating_add(1)));
                    self.tick(1)?;
                    let best = runs
                        .iter()
                        .fold(Ends::NONE, |best, r| ends.over((place(r.0), place(r.1)), best));
                    self.total_value(&ends.total(best), agg, c, &plan.d, acc)?
                } else if let ([r], true) = (runs, carried) {
                    let (start, mut sum) = match grown.take() {
                        Some((run, sum)) if run.0 == r.0 && run.1 <= r.1 => (run.1, sum),
                        _ => (r.0, Total::new(acc)),
                    };
                    let new = groups.get(place(start)..place(r.1)).unwrap_or_default();
                    self.tick(new.len())?;
                    for (_, g) in new {
                        sum.add(agg, acc, *g);
                    }
                    let v = self.total_value(&sum, agg, c, &plan.d, acc)?;
                    grown = Some((*r, sum));
                    v
                } else {
                    buf.clear();
                    for r in runs {
                        let own = groups.get(place(r.0)..place(r.1)).unwrap_or_default();
                        buf.extend(own.iter().map(|(_, g)| *g));
                    }
                    self.tick(buf.len())?;
                    self.groups_value(agg, c, &plan, carried, &mut buf)?
                };
                if let [r] = runs {
                    last_made = Some((*r, v.clone()));
                }
                if let Some(slot) = out.get_mut(*i as usize) {
                    *slot = v;
                }
            }
        }
        Ok(Some(out))
    }

    /// [`Engine::grouped_plan`] with the last of `groups` read by the number that `of_code` gives each of its codes;
    /// `None` too where a row leads to several values of a column.
    fn plan_by(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        groups: &[ColId],
        of_code: &[u32],
    ) -> Result<Option<super::VecPlan>, Fail> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let mut read = self.read_through(fc, t, groups)?;
        let listed = groups.len().saturating_sub(1);
        let Some(at) = read.pos.iter().position(|p| *p == listed) else {
            return Ok(None);
        };
        let Some((_, l)) = read.keys.get_mut(at).filter(|_| read.fanned.is_empty()) else {
            return Ok(None);
        };
        *l = l.numbered_by(of_code);
        let entry = self.entry(agg, c, &d, t, n, fc, read.base.filters, &read.keys)?;
        Ok(entry.map(|entry| super::VecPlan {
            agg,
            c,
            d,
            entry,
            pos: read.pos,
        }))
    }

    /// [`Engine::vector_plan`] of the cells `combos` alone, some of all there are: each column is numbered by the values these have,
    /// so that the scan holds nothing for the others, and its rows are those of these values. With the cells by these numbers. `None`: a
    /// row leads to several values of a column, or no column reaches the table.
    pub(in crate::preview::general) fn plan_of_part(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<(super::VecPlan, Combos)>, Fail> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let read = self.read_unmade(fc, t, groups)?;
        if !read.fanned.is_empty() || read.keys.is_empty() || read.keys.iter().any(|(_, l)| l.numbers_rows())
        {
            return Ok(None);
        }
        self.tick(combos.len())?;
        let mut fc = fc.child();
        // (for each column that is read, the number of each of its codes among those of the cells; 0: none has it)
        let mut numbers: Vec<Option<Vec<u32>>> = vec![None; groups.len()];
        for (at, g) in read.pos.iter().filter_map(|p| Some((*p, *groups.get(*p)?))) {
            let mut number = vec![0u32; self.col(g)?.values.len().max(1)];
            for combo in combos.iter() {
                if let Some(x) = combo.get(at).and_then(|k| number.get_mut(*k as usize)) {
                    *x = 1;
                }
            }
            let mut held: Vec<u32> = Vec::new();
            for (code, x) in (0u32..).zip(number.iter_mut()).filter(|(_, x)| **x != 0) {
                held.push(code);
                *x = u32::try_from(held.len()).unwrap_or(u32::MAX);
            }
            let told = fc.filters.iter().any(|f| *f.cols == [g]);
            if !told && held.len().saturating_mul(2) < number.len() {
                let few = self.codes_filter(g, &held)?;
                fc.filters.push(few);
            }
            if let Some(slot) = numbers.get_mut(at) {
                *slot = Some(number);
            }
        }
        let mut read = self.read_through(&fc, t, groups)?;
        for ((_, l), p) in read.keys.iter_mut().zip(&read.pos) {
            let Some(of_code) = numbers.get(*p).and_then(Option::as_ref) else {
                return Ok(None);
            };
            *l = l.numbered_by(of_code);
        }
        let entry = self.entry(agg, c, &d, t, n, &fc, read.base.filters, &read.keys)?;
        let charge = self.charge_bytes(
            &|| format!("the numbers of {} cells", combos.len()),
            Combos::bytes_for(groups.len(), combos.len()),
        )?;
        let (codes, width): (&[u32], usize) = (&combos.codes, combos.width);
        let of_row = |row: usize| {
            let from = row.saturating_mul(width);
            codes.get(from..from.saturating_add(width)).unwrap_or_default()
        };
        let own = Combos::filled(groups.len(), combos.len(), |row, out| {
            for ((o, code), number) in out.iter_mut().zip(of_row(row)).zip(&numbers) {
                *o = number
                    .as_ref()
                    .map_or(*code, |number| number.get(*code as usize).copied().unwrap_or(0));
            }
        })
        .charged(charge);
        Ok(entry.map(|entry| {
            let plan = super::VecPlan {
                agg,
                c,
                d,
                entry,
                pos: read.pos,
            };
            (plan, own)
        }))
    }

    /// `agg(c)` of the groups `of` of `plan` together.
    fn groups_value(
        &mut self,
        agg: Agg,
        c: ColId,
        plan: &super::VecPlan,
        carried: bool,
        of: &mut [usize],
    ) -> Result<V, Fail> {
        of.sort_unstable();
        if !carried || of.len() < 2 {
            return self.fold(agg, c, &plan.d, &plan.entry, of);
        }
        let mut sum = Total::new(&plan.entry.acc);
        for g in of.iter() {
            sum.add(agg, &plan.entry.acc, *g);
        }
        self.total_value(&sum, agg, c, &plan.d, &plan.entry.acc)
    }

    /// Whether the scan of `c` by `cols`, the last of which are the days of the lists `l`, reads every day, though the cells' lists
    /// `of` hold a few (the last one of each month): the filter `fewer` skips hardly any row, the days make few groups, and
    /// what is asked next over other days is then added up from them.
    fn days_kept_whole(
        &mut self,
        c: ColId,
        (l, of): (&Lists, &[u32]),
        cols: &[ColId],
        (fewer, all): (&FCtx, &FCtx),
    ) -> Result<bool, Fail> {
        // (one list for all the cells is a card's, or a filter: no other days are on their way)
        if l.len() < 2 || !self.is_date_key(l.col) {
            return Ok(false);
        }
        let mut groups = DAY_GROUPS.get();
        for g in cols {
            groups = groups.saturating_mul(self.col(*g)?.values.len().max(1));
        }
        let t = self.col_table(c)?;
        // (a scan of these days is made for what is asked beside too)
        Ok(groups <= self.rows(t)?
            && self.wider_over(l, &l.together(of.iter().copied()))?.is_none()
            && !self.spares_half(t, fewer, all)?)
    }

    /// Whether a scan of `t` reads less than half as many rows under `fewer` as under `all`.
    fn spares_half(&mut self, t: TabId, fewer: &FCtx, all: &FCtx) -> Result<bool, Fail> {
        let n = self.rows(t)?;
        let left = |eng: &mut Self, fc: &FCtx| {
            let p = eng.pred(fc, t)?;
            Ok::<usize, Fail>(p.map_or(n, |p| p.selection().rows_read()))
        };
        let (fewer, all) = (left(self, fewer)?, left(self, all)?);
        Ok(fewer.saturating_mul(2) < all)
    }

    /// The filter of a scan made for the values `codes` of the column of `l` and for others.
    fn wider_over(&mut self, l: &Lists, codes: &[u32]) -> Result<Option<super::super::Filter>, Fail> {
        let holds = |f: &&super::super::Filter| {
            matches!(&f.kind, super::super::FKind::Codes(a) if f.cols.as_slice() == [l.col]
                && codes.iter().all(|c| a.get(*c as usize) == Some(&true)))
        };
        Ok(self.store_mut()?.wider.values().find(holds).cloned())
    }

    /// The filter on the values of `l` that some of the cells' lists `of` hold, when these are few: the scan reads
    /// their rows alone.
    fn few_listed(&mut self, l: &Lists, of: &[u32]) -> Result<Option<super::super::Filter>, Fail> {
        let codes = l.together(of.iter().copied());
        self.tick(l.order.len())?;
        if codes.len().saturating_mul(4) >= l.order.len() {
            // (a scan made for these lists and for others keeps their values: its groups are asked for)
            return self.wider_over(l, &codes);
        }
        self.codes_filter(l.col, &codes).map(Some)
    }
}

#[cfg(test)]
thread_local! {
    /// How many times lists were answered from a grouping made before.
    pub(in crate::preview::general) static READ_BEFORE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many cells had their least or greatest from a tree.
    pub(in crate::preview::general) static TREES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times values that no list tells apart were put together.
    pub(in crate::preview::general) static STRETCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretches_hold_what_the_lists_hold() {
        let order: Vec<u32> = (0..40).rev().collect();
        // (the last list is not asked for; one begins where another ends, one has two runs, one none)
        let of: [&[Run]; 6] = [
            &[(3, 12)],
            &[(5, 20)],
            &[(20, 31)],
            &[(0, 3), (12, 14)],
            &[(7, 7)],
            &[(1, 2)],
        ];
        let mut first = vec![0u32];
        let mut runs = Vec::new();
        for r in of {
            runs.extend_from_slice(r);
            first.push(runs.len() as u32);
        }
        let l = Lists::new(0, Arc::new(order), (first, runs));
        let s = l.stretches([0, 1, 2, 3, 4, 1].into_iter(), false).unwrap();
        assert!(s.lists.order.len() < 12, "{:?}", s.lists.order);
        for k in 0..5 {
            let want: std::collections::BTreeSet<u32> = l.codes(k).collect();
            let has: Vec<u32> = s.lists.codes(k).collect();
            let got = (0u32..40)
                .filter(|c| has.contains(&s.of_code[*c as usize]))
                .collect();
            assert_eq!(want, got, "list {k}");
        }
        assert!(
            l.stretches([5].into_iter(), false)
                .is_some_and(|s| s.lists.order.len() == 1)
        );
    }
}
