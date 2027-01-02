//! One order for every question of place in the plan by blocks (`docs/dev/engine.md`, "One order for every question
//! of place"): the different values
//! of each cell in their order, with how many of its rows come up to each. The place of a value is a count of those before it;
//! the value at a place is looked for among the numbers of a cell without a sort; the rows between two places are cut out of the
//! others.
//!
//! Role: rank dax-expression row

use super::super::super::storage::blocks::stops;
use super::super::super::{num, number_order};
use super::super::plan::{Ordered, Paged, Read, Stands};
use super::pages::rows_asked;
use super::*;
use crate::preview::{Nth, seam};
use bicraft_env::seams::Seam;
use bicraft_scan::placed::{self, NOT_HELD, Told};

/// Counts of the rows of each value in each cell, for each row: beside more of them the rows are sorted.
const COUNTS_PER_ROW: Seam = Seam::new("batch::standing::COUNTS_PER_ROW", 2);
/// Counts made whatever the rows.
const FEW_COUNTS: Seam = seam("batch::standing::FEW_COUNTS", 1 << 16, 8);
/// Different places of a percentile for each of which the store is asked by itself, where it does not give its groups.
const FEW_PLACES: Seam = seam("batch::standing::FEW_PLACES", 8, 2);

// The tables whose rows were ranked by the codes of their column, or counted between the few that asked, in a test.
#[cfg(test)]
thread_local! {
    pub(in super::super) static FEW_ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in super::super) static BY_CODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Bytes held for each row while places are told of all of them.
pub(super) const ROW_BYTES: usize = placed::BYTES + 12;

/// Rows, with those that ask, from which places are told of all of them at once.
const MANY_KEYS: Seam = seam("batch::standing::MANY_KEYS", 1 << 14, 12);
/// Counters of the rows of each value in each cell: past them a worker's are not near it, and rows are put in order for less.
const COUNTERS: Seam = seam("batch::standing::COUNTERS", 1 << 19, 48);
/// Rows, fewest, for each counter.
const ROWS_PER_COUNTER: Seam = seam("batch::standing::ROWS_PER_COUNTER", 8, 2);

/// Rows, fewest, for each of those that ask from which these are put in order, and not the rows.
const ROWS_PER_ASK: Seam = seam("batch::standing::ROWS_PER_ASK", 64, 8);

/// What puts rows in order: a key for each, or for each value that they repeat.
pub(super) struct Keyed {
    of: Vec<u64>,
    codes: Option<Codes>,
    /// Those that have no place among the others.
    out: Option<Vec<bool>>,
}

/// Rows by the cell each is in, or asks of, and by key.
pub(super) struct Among<'a> {
    pub(super) cell: &'a (dyn Fn(usize) -> usize + Sync),
    pub(super) keys: &'a Keyed,
    pub(super) n: usize,
}

/// Rows that tie with the last of a page, looked at first.
const LOOKED: Seam = seam("batch::standing::LOOKED", 64, 2);

/// Rows asking of each cell, on average, up to which its values are read for each rather than put in order once.
const ASKS_A_CELL: Seam = Seam::new("batch::standing::ASKS_A_CELL", 4);

/// The codes that a cell holds, and the rows of each.
type Counted = Vec<(u32, u64)>;

/// Where a key stands in a cell: the rows and the different values before it.
#[derive(Clone, Copy, Default)]
pub(super) struct Before {
    pub(super) rows: u32,
    pub(super) values: u32,
    /// A row of the cell has it.
    pub(super) held: bool,
}

/// The different keys of each cell, ascending, and how many of its rows come up to each.
pub(super) struct Standing {
    first: Vec<usize>,
    keys: Vec<u64>,
    upto: Vec<u32>,
    /// One key in so many, by which a key is first looked for.
    marks: Vec<u64>,
}

/// Keys between two marks: those of a few lines of a processor's cache.
const MARKED: Seam = Seam::new("batch::standing::MARKED", 64);

impl Keyed {
    fn code(&self, i: usize) -> usize {
        match &self.codes {
            None => i,
            Some(codes) => codes.get(i).map_or(usize::MAX, |c| *c as usize),
        }
    }

    /// How many of `n` rows of each of `count` cells have no place; `None`: all of them have one.
    pub(super) fn placeless(
        &self,
        cell: &(dyn Fn(usize) -> usize + Sync),
        (n, count): (usize, usize),
    ) -> Option<Vec<u32>> {
        self.out.as_ref()?;
        let mut met = vec![0u32; count];
        for i in (0..n).looking().filter(|i| self.at(*i).is_none()) {
            if let Some(k) = met.get_mut(cell(i)) {
                *k = k.saturating_add(1);
            }
        }
        Some(met)
    }

    /// Takes the place away from the blanks of `c`, the `n` values that the keys were made of.
    fn leave_blanks(&mut self, c: &Column, n: usize) {
        let (c, n, _) = once_each(c, n);
        let was = self.out.take();
        let out = |k: usize| was.as_ref().is_some_and(|o| o.get(k) == Some(&true)) || c.get(k).is_blank();
        self.out = Some(pool::table(n, out));
    }

    /// The key of row `i`; `None`: it has no place.
    fn at(&self, i: usize) -> Option<u64> {
        self.of_code(self.code(i))
    }

    fn of_code(&self, k: usize) -> Option<u64> {
        match self.out.as_ref().and_then(|o| o.get(k)) {
            Some(true) => None,
            _ => self.of.get(k).copied(),
        }
    }
}

/// Whether `c` is a dictionary of plain numbers, which are as they are.
fn of_numbers(c: &Column) -> bool {
    matches!(c.data, Data::Nums(..) | Data::Units(..))
}

/// The values of `c` once each where its `n` rows may repeat them, how many they are, and which is that of each row.
fn once_each(c: &Column, n: usize) -> (Column, usize, Option<Codes>) {
    match &c.data {
        Data::Coded(d, codes) if d.len() <= n.saturating_mul(2) && c.err.is_none() => {
            (d.all().clone(), d.len(), Some(Arc::clone(codes)))
        }
        _ => (c.clone(), n, None),
    }
}

/// What orders the numbers `a` of `n` rows, and the numbers `b` of `m` others among them, from the largest where `desc`.
pub(super) fn keyed(a: &Column, n: usize, b: &Column, m: usize, desc: bool) -> [Keyed; 2] {
    let ((a, n, of), (b, m, by)) = (once_each(a, n), once_each(b, m));
    let mut all = ranked_keys(&a, n, &b, m);
    if desc {
        turn(&mut all);
    }
    let rest = all.split_off(n.min(all.len()));
    let nan = |c: &Column, n: usize| {
        let of = |i: usize| match &c.data {
            Data::Nums(_, v, blank) => {
                let blank = || blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
                v.get(i).is_some_and(|x| x.is_nan()) && !blank()
            }
            _ => matches!(*c.get(i), V::Num(x) | V::Date(x) if x.is_nan()),
        };
        // (whole numbers and amounts are none)
        let may = !matches!(c.data, Data::Units(..) | Data::Wholes(..));
        let some = |t: usize| {
            let from = t.saturating_mul(TASK.get());
            (from..from.saturating_add(TASK.get()).min(n)).any(of)
        };
        let tasks = if may { n.div_ceil(TASK.get()) } else { 0 };
        let met = pool::map(tasks, some).unwrap_or_else(|| (0..tasks).looking().map(some).collect());
        met.contains(&true).then(|| (0..n).map(of).collect())
    };
    let own = Keyed {
        of: all,
        codes: of,
        out: nan(&a, n),
    };
    let asks = Keyed {
        of: rest,
        codes: by,
        out: nan(&b, m),
    };
    [own, asks]
}

/// Turns the order of `keys` round.
pub(super) fn turn(keys: &mut [u64]) {
    // (nothing there can fail)
    let _done = pool::parts(keys, 1, |_, part| part.iter_mut().for_each(|k| *k = !*k));
}

/// The least of `of` in each of `count` cells.
fn least_of(cell: &(dyn Fn(usize) -> usize + Sync), of: &[u32], count: usize) -> Vec<u32> {
    let tasks = (of.len() / count.saturating_mul(4).max(1)).clamp(1, 16);
    let share = of.len().div_ceil(tasks).max(1);
    let task = |t: usize| {
        let from = t.saturating_mul(share);
        let own = of.get(from..).unwrap_or(&[]).iter().take(share);
        let mut least = vec![u32::MAX; count];
        for (i, x) in (from..).zip(own) {
            if let Some(l) = least.get_mut(cell(i)) {
                *l = (*l).min(*x);
            }
        }
        least
    };
    let parts: Vec<Vec<u32>> = pool::map(tasks, task).unwrap_or_else(|| (0..tasks).map(task).collect());
    let mut parts = parts.into_iter();
    let mut all = parts.next().unwrap_or_default();
    for p in parts {
        all.iter_mut().zip(p).for_each(|(a, b)| *a = (*a).min(b));
    }
    all
}

/// For each row of `asks` (`None`: of `own`), how many rows of `own` are before its key in its cell, of `count`, or (`dense`) how
/// many of their different keys: all put in order at once, by value where rows repeat few of them, and the places written back
/// from there. `None`: few rows, or a key without a place.
pub(super) fn told_at_once(
    own: &Among<'_>,
    asks: Option<&Among<'_>>,
    count: usize,
    dense: bool,
) -> Option<Vec<u32>> {
    let all = own.n.saturating_add(asks.map_or(0, |a| a.n));
    if all < MANY_KEYS.get() || own.keys.out.is_some() || asks.is_some_and(|a| a.keys.out.is_some()) {
        return None;
    }
    let told = if dense { Told::Values } else { Told::Rows };
    // the keys, those of the rows that ask after the others'; and which is that of each row
    let slots = own.keys.of.len();
    let both = slots.saturating_add(asks.map_or(0, |a| a.keys.of.len()));
    let key = |k: usize| match k.checked_sub(slots) {
        None => own.keys.of.get(k).copied().unwrap_or(0),
        Some(k) => asks.and_then(|a| a.keys.of.get(k)).copied().unwrap_or(0),
    };
    let slot = |i: usize| match (i.checked_sub(own.n), asks) {
        (Some(i), Some(a)) => slots.saturating_add(a.keys.code(i)),
        _ => own.keys.code(i),
    };
    let cell = |i: usize| match (i.checked_sub(own.n), asks) {
        (Some(i), Some(a)) => (a.cell)(i),
        _ => (own.cell)(i),
    };
    // (the rows asked for are the last ones, or all)
    let (first, n) = asks.map_or((0, own.n), |a| (own.n, a.n));
    let weight = |i: usize| u32::from(i < own.n);
    if count == 1 && both.saturating_mul(4) > all {
        let keyed = |i: usize| key(slot(i));
        return match asks {
            None => placed::before(all, keyed, None, told),
            // (none may be ranked: those that ask are not)
            Some(_) => {
                let made = placed::before_weighed(all, (keyed, None), weight, told)?;
                Some(made.get(first..)?.to_vec())
            }
        };
    }
    // the place of each key among them all
    let place = placed::before(both, key, None, Told::Values)?;
    let part = |t: usize| {
        place
            .chunks(TASK.get())
            .nth(t)
            .and_then(|p| p.iter().max())
            .copied()
    };
    let most = pool::map(place.len().div_ceil(TASK.get()), part)?
        .into_iter()
        .flatten()
        .max()?;
    let wide = (most as usize).saturating_add(1);
    let place = |i: usize| place.get(slot(i)).map_or(usize::MAX, |p| *p as usize);
    let counters = wide.saturating_mul(count);
    if counters <= COUNTERS.get() && counters.saturating_mul(ROWS_PER_COUNTER.get()) <= own.n {
        let at = |i: usize| cell(i).saturating_mul(wide).saturating_add(place(i));
        let mut counts = group::counted_by(own.n, &at, counters);
        for own in counts.chunks_mut(wide) {
            let mut before = 0u32;
            for k in own {
                let rows = std::mem::replace(k, before);
                before = before.saturating_add(if dense { u32::from(rows > 0) } else { rows });
            }
        }
        let one = |i: usize| counts.get(at(first.saturating_add(i))).copied().unwrap_or(0);
        return Some(pool::table(n, one));
    }
    // (cell after cell: what those before hold is taken away, the least of a cell having nothing before it there)
    let keyed = |i: usize| {
        (cell(i) as u64)
            .saturating_mul(wide as u64)
            .saturating_add(place(i) as u64)
    };
    let most = (count as u64).checked_mul(wide as u64)?;
    let made = match most <= u64::from(u32::MAX) {
        // (read twice where the rows are dealt: what tells it is looked up once)
        true => {
            let held = pool::table(all, |i| keyed(i) as u32);
            let held = |i: usize| held.get(i).copied().map_or(0, u64::from);
            placed::before_weighed(all, (held, Some(most)), weight, told)?
        }
        false => placed::before_weighed(all, (keyed, Some(most)), weight, told)?,
    };
    let least = match count {
        1 => vec![0],
        _ => least_of(&cell, &made, count),
    };
    let one = |i: usize| {
        let i = first.saturating_add(i);
        let before = least.get(cell(i)).copied().unwrap_or(0);
        made.get(i).copied().unwrap_or(0).saturating_sub(before)
    };
    Some(pool::table(n, one))
}

/// Where the keys of `n` rows that ask stand in the cell of each, whose values are `each`: the rows before are added up, none of
/// the values put in order. (How many values are before is not told.) `None`: so many ask that an order costs less.
fn few_asked(
    each: &[Counted],
    keys: &Keyed,
    cell: &(dyn Fn(usize) -> usize + Sync),
    asks: &Keyed,
    n: usize,
) -> Option<Vec<Before>> {
    let of = |i: usize| each.get(cell(i)).map_or(&[][..], Vec::as_slice);
    let all = each.iter().map(Vec::len).fold(0, usize::saturating_add);
    let read = (0..n).map(|i| of(i).len()).fold(0, usize::saturating_add);
    if n > each.len().saturating_mul(ASKS_A_CELL.get()) || read > all.saturating_mul(ASKS_A_CELL.get()) {
        return None;
    }
    pool::map(n, |i| {
        let Some(own) = asks.at(i) else {
            return Before::default();
        };
        let mut before = 0u64;
        let mut held = false;
        for (k, rows) in of(i) {
            if let Some(k) = keys.of_code(*k as usize) {
                before = before.wrapping_add(if k < own { *rows } else { 0 });
                held |= k == own;
            }
        }
        Before {
            rows: u32::try_from(before).unwrap_or(u32::MAX),
            values: 0,
            held,
        }
    })
}

/// Where the keys of `asks`, far fewer than the rows of `own`, stand in the cell of each, of `count`: those of a cell are put in
/// order, and each of its rows counted where it falls between two of them. (How many values are before is not told.) `None`: so
/// many ask that an order of the rows costs less.
pub(super) fn few_among(own: &Among<'_>, asks: &Among<'_>, count: usize) -> Option<Vec<Before>> {
    if asks.n.max(count).saturating_mul(ROWS_PER_ASK.get()) > own.n {
        return None;
    }
    let mut each: Vec<Vec<u64>> = vec![Vec::new(); count];
    for i in 0..asks.n {
        if let (Some(k), Some(of)) = (asks.keys.at(i), each.get_mut((asks.cell)(i))) {
            of.push(k);
        }
    }
    // (for each of a cell the rows before it, then those that tie with it; those after them all)
    let mut from = Vec::with_capacity(count);
    let mut slots = 0usize;
    for of in &mut each {
        of.sort_unstable();
        of.dedup();
        from.push(slots);
        slots = slots.saturating_add(of.len().saturating_mul(2)).saturating_add(1);
    }
    let slot = |of: &[u64], k: u64| {
        let p = of.partition_point(|a| *a < k);
        let tied = of.get(p) == Some(&k);
        (p.saturating_mul(2).saturating_add(usize::from(tied)), tied)
    };
    let at = |i: usize| {
        let c = (own.cell)(i);
        match (own.keys.at(i), each.get(c), from.get(c)) {
            (Some(k), Some(of), Some(from)) => from.saturating_add(slot(of, k).0),
            _ => usize::MAX,
        }
    };
    let mut counts = group::counted_by(own.n, &at, slots);
    // (the rows up to each, in its cell)
    for (of, from) in each.iter().zip(&from) {
        let to = from.saturating_add(of.len().saturating_mul(2)).saturating_add(1);
        let mut upto = 0u32;
        for k in counts.get_mut(*from..to)? {
            upto = upto.saturating_add(*k);
            *k = upto;
        }
    }
    #[cfg(test)]
    FEW_ASKED.with(|n| n.set(n.get().saturating_add(1)));
    let one = |i: usize| {
        let c = (asks.cell)(i);
        let (Some(k), Some(of), Some(from)) = (asks.keys.at(i), each.get(c), from.get(c)) else {
            return Before::default();
        };
        let tied = from.saturating_add(slot(of, k).0);
        let upto = |at: usize| counts.get(at).copied().unwrap_or(0);
        let before = upto(tied.saturating_sub(1));
        Before {
            rows: before,
            values: 0,
            held: upto(tied) > before,
        }
    };
    Some((0..asks.n).map(one).collect())
}

/// For each row of `asks`, how many of the rows of the values `held` (their codes in `keys`, with the rows of each) are before its
/// key; [`NOT_HELD`] where none has it. `None`: few of them, or a key without a place.
fn held_at_once(held: &[(u32, u64)], keys: &Keyed, asks: &Among<'_>) -> Option<Vec<u32>> {
    let (own, slots) = (held.len(), asks.keys.of.len());
    let all = own.saturating_add(slots);
    if own < MANY_KEYS.get()
        || asks.keys.out.is_some()
        || held.iter().any(|(k, _)| keys.of_code(*k as usize).is_none())
    {
        return None;
    }
    let key = |i: usize| match i.checked_sub(own) {
        None => held
            .get(i)
            .and_then(|(k, _)| keys.of_code(*k as usize))
            .unwrap_or(0),
        Some(k) => asks.keys.of.get(k).copied().unwrap_or(0),
    };
    let weight = |i: usize| {
        held.get(i)
            .map_or(0, |(_, n)| u32::try_from(*n).unwrap_or(u32::MAX))
    };
    let made = placed::before_weighed(all, (key, None), weight, Told::Held)?;
    let one = |i: usize| {
        made.get(own.saturating_add(asks.keys.code(i)))
            .copied()
            .unwrap_or(NOT_HELD)
    };
    Some(pool::table(asks.n, one))
}

impl Standing {
    /// That of `n` rows, each in the cell `cell` of `count`: counted by value where the rows repeat few of them, else sorted.
    pub(super) fn of(
        cell: &(dyn Fn(usize) -> usize + Sync),
        keys: &Keyed,
        n: usize,
        count: usize,
    ) -> Standing {
        let mut made = Standing {
            first: vec![0],
            keys: Vec::new(),
            upto: Vec::new(),
            marks: Vec::new(),
        };
        let most = n.saturating_mul(COUNTS_PER_ROW.get()).max(FEW_COUNTS.get());
        if keys.codes.is_some() && keys.of.len().saturating_mul(count) <= most {
            let mut each: Vec<u64> = (0..keys.of.len())
                .looking()
                .filter_map(|k| keys.of_code(k))
                .collect();
            pool::sort(&mut each);
            each.dedup();
            let place: Vec<usize> = pool::table(keys.of.len(), |k| {
                keys.of_code(k)
                    .map_or(usize::MAX, |x| each.partition_point(|e| *e < x))
            });
            let wide = each.len();
            let at = |i: usize| match place.get(keys.code(i)) {
                None | Some(&usize::MAX) => usize::MAX,
                Some(p) => cell(i).saturating_mul(wide).saturating_add(*p),
            };
            let counts = group::counted_by(n, &at, wide.saturating_mul(count));
            for c in 0..count {
                let from = c.saturating_mul(wide);
                let own = counts.get(from..from.saturating_add(wide)).unwrap_or_default();
                let mut upto = 0u32;
                for (k, met) in each.iter().zip(own).looking().filter(|(_, met)| **met > 0) {
                    upto = upto.saturating_add(*met);
                    made.keys.push(*k);
                    made.upto.push(upto);
                }
                made.first.push(made.keys.len());
            }
            return made.marked();
        }
        if count == 1 {
            let mut order: Vec<u64> = match keys.out {
                None => pool::table(n, |i| keys.at(i).unwrap_or(0)),
                Some(_) => (0..n).looking().filter_map(|i| keys.at(i)).collect(),
            };
            pool::sort(&mut order);
            for own in order.chunk_by(|a, b| a == b).looking() {
                let before = made.upto.last().copied().unwrap_or(0);
                made.keys.extend(own.first());
                made.upto.push(before.saturating_add(row_number(own.len())));
            }
            made.first.push(made.keys.len());
            return made.marked();
        }
        let mut order: Vec<(u32, u64)> = match keys.out {
            None => pool::table(n, |i| (row_number(cell(i)), keys.at(i).unwrap_or(0))),
            Some(_) => (0..n)
                .looking()
                .filter_map(|i| Some((row_number(cell(i)), keys.at(i)?)))
                .collect(),
        };
        pool::sort(&mut order);
        let (mut last, mut upto) = (None, 0u32);
        for (c, k) in order.into_iter().looking() {
            if last == Some((c, k)) {
                upto = upto.saturating_add(1);
                if let Some(slot) = made.upto.last_mut() {
                    *slot = upto;
                }
                continue;
            }
            while made.first.len() <= c as usize {
                made.first.push(made.keys.len());
                upto = 0;
            }
            upto = upto.saturating_add(1);
            made.keys.push(k);
            made.upto.push(upto);
            last = Some((c, k));
        }
        made.first.resize(count.saturating_add(1), made.keys.len());
        made.marked()
    }

    fn marked(mut self) -> Standing {
        self.marks = self.keys.iter().step_by(MARKED.get()).copied().collect();
        self
    }

    /// How many keys of those from `from` up to `to` are before `k`.
    fn keys_before(&self, (from, to): (usize, usize), k: u64) -> usize {
        // the marks among them, then the keys between the two that `k` is between
        let (low, high) = (from.div_ceil(MARKED.get()), to.div_ceil(MARKED.get()));
        let marks = self.marks.get(low..high).unwrap_or_default();
        let next = low.saturating_add(marks.partition_point(|x| *x < k));
        let start = match next == low {
            true => from,
            false => next.saturating_sub(1).saturating_mul(MARKED.get()),
        };
        let end = next.saturating_mul(MARKED.get()).clamp(start, to.max(start));
        let own = self.keys.get(start..end).unwrap_or_default();
        start
            .saturating_add(own.partition_point(|x| *x < k))
            .saturating_sub(from)
    }

    /// That of `count` cells, `each` giving the values of one by their codes and the rows of each.
    fn of_groups(count: usize, keys: &Keyed, each: &(dyn Fn(usize) -> Vec<(u32, u64)> + Sync)) -> Standing {
        let one = |c: usize| {
            let own = each(c).into_iter();
            let mut own: Vec<(u64, u64)> = own
                .filter_map(|(k, n)| Some((keys.of_code(k as usize)?, n)))
                .collect();
            own.sort_unstable_by_key(|(k, _)| *k);
            own.dedup_by(|b, a| {
                let same = a.0 == b.0;
                if same {
                    a.1 = a.1.saturating_add(b.1);
                }
                same
            });
            own
        };
        let mut made = Standing {
            first: vec![0],
            keys: Vec::new(),
            upto: Vec::new(),
            marks: Vec::new(),
        };
        let parts = pool::map(count, one).unwrap_or_else(|| (0..count).map(one).collect());
        for own in parts {
            let mut upto = 0u64;
            for (k, n) in own {
                upto = upto.saturating_add(n);
                made.keys.push(k);
                made.upto.push(u32::try_from(upto).unwrap_or(u32::MAX));
            }
            made.first.push(made.keys.len());
        }
        made.marked()
    }

    /// Where the key `k` stands in the cell `c`.
    fn before(&self, c: usize, k: u64) -> Before {
        let at = |c: usize| self.first.get(c).copied().unwrap_or(self.keys.len());
        let (from, to) = (at(c), at(c.saturating_add(1)));
        let values = self.keys_before((from, to), k);
        let last = values
            .checked_sub(1)
            .and_then(|v| self.upto.get(from.saturating_add(v)));
        Before {
            rows: last.copied().unwrap_or(0),
            values: row_number(values),
            held: from.saturating_add(values) < to && self.keys.get(from.saturating_add(values)) == Some(&k),
        }
    }

    /// Where the key of each of `n` rows that ask stands, in the cell each asks of: each value once where they repeat it.
    pub(super) fn asked(
        &self,
        cell: &(dyn Fn(usize) -> usize + Sync),
        keys: &Keyed,
        n: usize,
    ) -> Vec<Before> {
        let count = self.first.len().saturating_sub(1);
        let of = |c: usize, k: Option<u64>| k.map_or_else(Before::default, |k| self.before(c, k));
        let wide = keys.of.len();
        let every = wide.saturating_mul(count);
        if keys.codes.is_none() || every.saturating_mul(2) > n || wide == 0 {
            return pool::table(n, |i| of(cell(i), keys.at(i)));
        }
        let each = pool::table(every, |i| {
            let c = i.checked_div(wide).unwrap_or(0);
            of(c, keys.of_code(i.saturating_sub(c.saturating_mul(wide))))
        });
        pool::table(n, |i| {
            let at = cell(i).saturating_mul(wide).saturating_add(keys.code(i));
            each.get(at).copied().unwrap_or_default()
        })
    }
}

/// The numbers of a column, read by row; `None` in a row: a blank.
struct Numbered {
    of: Vec<f64>,
    blank: Option<Vec<bool>>,
    codes: Option<Codes>,
}

impl Numbered {
    /// Those of `n` rows of `c`; `None`: some value is no number that a double holds.
    fn of(c: &Column, n: usize) -> Option<Numbered> {
        let (each, len, codes) = once_each(c, n);
        let (of, blank) = doubles(&each, len)?;
        Some(Numbered { of, blank, codes })
    }

    fn at(&self, i: usize) -> Option<f64> {
        let k = match &self.codes {
            None => i,
            Some(codes) => *codes.get(i)? as usize,
        };
        match self.blank.as_ref().and_then(|b| b.get(k)) {
            Some(true) => None,
            _ => self.of.get(k).copied(),
        }
    }
}

impl Numbered {
    /// The numbers of `rows`, in parts that every thread makes.
    fn of_rows(&self, rows: &[u32]) -> Vec<Vec<f64>> {
        let each: Vec<&[u32]> = rows.chunks(MANY_ROWS.get() / 4).collect();
        let part = |t: usize| -> Vec<f64> {
            let own = each.get(t).copied().unwrap_or_default();
            let mut xs = Vec::with_capacity(own.len());
            xs.extend(own.iter().filter_map(|r| self.at(*r as usize)));
            xs
        };
        pool::map(each.len(), part).unwrap_or_else(|| (0..each.len()).map(part).collect())
    }
}

/// The number `nth` is at among those of `parts`: only those between two of a sample, which hold it, are gathered. `None`: out of
/// range.
fn at_once(parts: &[Vec<f64>], nth: Nth) -> Option<f64> {
    let n: usize = parts.iter().map(Vec::len).sum();
    let (row, part) = nth.place(n as u64)?;
    let row = usize::try_from(row).ok().filter(|r| *r < n)?;
    let mut sample: Vec<f64> = Vec::new();
    let step = (n / SAMPLE.get()).max(1);
    parts.iter().for_each(|p| sample.extend(p.iter().step_by(step)));
    sample.sort_unstable_by(|a, b| number_order(*a, *b));
    let at = (row as u128 * sample.len() as u128 / n as u128) as usize;
    let margin = sample.len() / 32;
    let low = at.checked_sub(margin).and_then(|i| sample.get(i)).copied();
    let high = sample.get(at.saturating_add(margin)).copied();
    let task = |t: usize| {
        let (mut before, mut held) = (0usize, Vec::new());
        for x in parts.get(t).into_iter().flatten() {
            if low.is_some_and(|l| number_order(*x, l).is_lt()) {
                before = before.saturating_add(1);
            } else if high.is_none_or(|h| number_order(*x, h).is_le()) {
                held.push(*x);
            }
        }
        (before, held)
    };
    let made = pool::map(parts.len(), task).unwrap_or_else(|| (0..parts.len()).map(task).collect());
    let before: usize = made.iter().map(|(b, _)| *b).sum();
    let mut held = pool::joined(made.into_iter().map(|(_, h)| h).collect());
    // (the number, and the next one, unless it is the last)
    let next = row.saturating_add(1).min(n.saturating_sub(1));
    let within = |r: usize| r.checked_sub(before).filter(|i| *i < held.len());
    let (i, last) = match (within(row), within(next)) {
        (Some(i), Some(j)) => (i, j == i),
        _ => {
            held = parts.concat();
            (row, next == row)
        }
    };
    let (_, a, after) = held.select_nth_unstable_by(i, |a, b| number_order(*a, *b));
    let b = after
        .iter()
        .copied()
        .min_by(|a, b| number_order(*a, *b))
        .filter(|_| !last);
    Some(Nth::between(*a, b.unwrap_or(*a), part))
}

/// Numbers looked at to know about where a place is among many.
const SAMPLE: Seam = seam("batch::standing::SAMPLE", 1 << 13, 32);

/// Rows from which lists are made on every thread.
const MANY_ROWS: Seam = seam("batch::standing::MANY_ROWS", 1 << 17, 64).of(4);

/// Whether two rows of a part, one after the other in `rows`, have the same `keys`.
pub(super) fn some_tie(rows: &[u32], part: &[u32], keys: &[Vec<u64>]) -> bool {
    let same = |a: u32, b: u32| {
        let (a, b) = (a as usize, b as usize);
        part.get(a) == part.get(b) && keys.iter().all(|k| k.get(a) == k.get(b))
    };
    let task = |t: usize| {
        let from = t.saturating_mul(TASK.get());
        let own = rows.get(from..from.saturating_add(TASK.get() + 1).min(rows.len()));
        let own = own.unwrap_or(&[]);
        own.iter().zip(own.iter().skip(1)).any(|(a, b)| same(*a, *b))
    };
    let tasks = rows.len().div_ceil(TASK.get());
    pool::map(tasks, task).is_none_or(|met| met.contains(&true))
}

/// [`in_turn`] of many rows: the place of each key among those of its kind, put together as the digits of one number while 64 bits
/// hold them, which then puts the rows in order. `None`: a worker failed.
fn in_turn_by_places(part: &[u32], keys: &[&Vec<u64>], n: usize) -> Option<Vec<u32>> {
    let bits = |most: u64| u64::BITS.saturating_sub(most.leading_zeros());
    let most = |of: &[u32]| of.iter().copied().max().map_or(0, u64::from);
    let mut all = pool::table(n, |r| part.get(r).copied().map_or(0, u64::from));
    let mut held = bits(most(part));
    for k in keys {
        let place = placed::before(n, |r| k.get(r).copied().unwrap_or(0), None, Told::Values)?;
        let own = bits(most(&place));
        if held.saturating_add(own) > u64::BITS {
            let made = placed::before(n, |r| all.get(r).copied().unwrap_or(0), None, Told::Values)?;
            held = bits(most(&made));
            all = pool::table(n, |r| made.get(r).copied().map_or(0, u64::from));
        }
        pool::parts(&mut all, 2, |from, out| {
            let place = place.get(from..).unwrap_or(&[]);
            for (a, p) in out.iter_mut().zip(place) {
                *a = *a << own | u64::from(*p);
            }
        })?;
        held = held.saturating_add(own);
    }
    placed::in_order(n, |r| all.get(r).copied().unwrap_or(0))
}

/// The rows, of `n`, by the part each is in, then by `keys` in turn, then as they are.
pub(super) fn in_turn(part: &[u32], keys: &[&Vec<u64>], n: usize) -> Vec<u32> {
    if n >= MANY_KEYS.get()
        && let Some(made) = in_turn_by_places(part, keys, n)
    {
        return made;
    }
    let key = |r: usize, k: usize| keys.get(k).and_then(|of| of.get(r)).copied().unwrap_or(0);
    let of = |r: usize| part.get(r).copied().unwrap_or(0);
    if keys.len() < 2 {
        let mut order: Vec<(u32, u64, u32)> = pool::table(n, |r| (of(r), key(r, 0), row_number(r)));
        pool::sort(&mut order);
        return order.into_iter().map(|(.., r)| r).collect();
    }
    let mut order: Vec<(u32, u64, u64, u32)> =
        pool::table(n, |r| (of(r), key(r, 0), key(r, 1), row_number(r)));
    pool::sort(&mut order);
    if keys.len() > 2 {
        // (the other keys are read for the rows alone that these two leave equal)
        let rest = |r: u32| (2..keys.len()).map(move |k| key(r as usize, k));
        for run in order.chunk_by_mut(|a, b| (a.0, a.1, a.2) == (b.0, b.1, b.2)) {
            if run.len() > 1 {
                run.sort_by(|a, b| rest(a.3).cmp(rest(b.3)));
            }
        }
    }
    order.into_iter().map(|(.., r)| r).collect()
}

/// How the rows are shared out: how many tasks, and how many rows each.
fn tasks_of(n: usize) -> (usize, usize) {
    let tasks = n.div_ceil(MANY_ROWS.get() / 4).clamp(1, 16);
    (tasks, n.div_ceil(tasks).max(1))
}

/// The rows of each cell, one list after the other, made by every thread: each its own rows, then those of a cell put together.
/// `None`: few rows, or cells about as many.
pub(super) fn lists_at_once(cell: &Map, n: usize, count: usize) -> Option<Lists> {
    let (tasks, each) = tasks_of(n);
    if n < MANY_ROWS.get() || count.saturating_mul(tasks).saturating_mul(4) > n {
        return None;
    }
    let range = |t: usize| {
        let from = t.saturating_mul(each).min(n);
        from..from.saturating_add(each).min(n)
    };
    let own = pool::map(tasks, |t| {
        let mut from = vec![0u32; count.saturating_add(1)];
        for i in range(t) {
            if let Some(k) = from.get_mut(place(cell, i).saturating_add(1)) {
                *k = k.saturating_add(1);
            }
        }
        let mut sum = 0u32;
        for k in &mut from {
            sum = sum.saturating_add(*k);
            *k = sum;
        }
        let mut next = from.clone();
        let mut rows = vec![0u32; range(t).len()];
        for i in range(t) {
            if let Some(k) = next.get_mut(place(cell, i)) {
                if let Some(slot) = rows.get_mut(*k as usize) {
                    *slot = row_number(i);
                }
                *k = k.saturating_add(1);
            }
        }
        (from, rows)
    })?;
    let mut first = Vec::with_capacity(count.saturating_add(1));
    first.push(0u32);
    let mut rows = vec![0u32; n];
    let mut left = rows.as_mut_slice();
    let mut places = Vec::with_capacity(count);
    for c in 0..count {
        let size = own.iter().map(|o| list(o, c).len()).sum();
        let (here, rest) = std::mem::take(&mut left).split_at_mut_checked(size)?;
        places.push(here);
        left = rest;
        first.push(
            first
                .last()
                .copied()
                .unwrap_or(0)
                .saturating_add(row_number(size)),
        );
    }
    let done = pool::each(places, |c, here| {
        let all = own.iter().flat_map(|o| list(o, c));
        here.iter_mut().zip(all).for_each(|(slot, r)| *slot = *r);
    });
    done.then_some((first, rows))
}

/// The rows, in their order, whose key is no further than that of the last one that their cell wants: a bound for each cell, found
/// from the least keys that each thread meets. `None`: as many are wanted as would be held whole.
pub(super) fn up_to_the_last(
    cell: &Map,
    n: usize,
    count: usize,
    key: &[u64],
    take: &[usize],
) -> Option<Vec<u32>> {
    let (tasks, each) = tasks_of(n);
    let wanted = take.iter().fold(0usize, |s, k| s.saturating_add((*k).min(n)));
    if n < MANY_ROWS.get()
        || wanted
            .saturating_add(count)
            .saturating_mul(tasks)
            .saturating_mul(4)
            > n
    {
        return None;
    }
    let home = |i: usize| if count == 1 { 0 } else { place(cell, i) };
    let range = |t: usize| {
        let from = t.saturating_mul(each).min(n);
        from..from.saturating_add(each).min(n)
    };
    // (the least keys met, cut back when they are twice as many as wanted; past the last of them none counts)
    let cut = |held: &mut Vec<u64>, want: usize| -> u64 {
        if held.len() < want {
            return u64::MAX;
        }
        let last = *held.select_nth_unstable(want.saturating_sub(1)).1;
        held.truncate(want);
        last
    };
    let parts = pool::map(tasks, |t| {
        let mut held: Vec<(Vec<u64>, u64)> = vec![(Vec::new(), u64::MAX); count];
        for i in range(t) {
            let c = home(i);
            let (Some(want), Some(k), Some((own, most))) = (take.get(c), key.get(i), held.get_mut(c)) else {
                continue;
            };
            if *want == 0 || *k > *most {
                continue;
            }
            own.push(*k);
            if own.len() >= want.saturating_mul(2).max(16) {
                *most = cut(own, *want);
            }
        }
        held
    })?;
    let mut most = vec![u64::MAX; count];
    for (c, slot) in most.iter_mut().enumerate() {
        let mut own: Vec<u64> = parts
            .iter()
            .flat_map(|p| p.get(c).map_or(&[][..], |(own, _)| own))
            .copied()
            .collect();
        *slot = cut(&mut own, take.get(c).copied().unwrap_or(0).max(1));
    }
    let kept = pool::map(tasks, |t| {
        let holds = |i: &usize| {
            let c = home(*i);
            take.get(c).is_some_and(|k| *k > 0) && key.get(*i) <= most.get(c)
        };
        range(t).filter(holds).map(row_number).collect::<Vec<u32>>()
    })?;
    Some(pool::joined(kept))
}

impl Run<'_, '_, '_> {
    /// The numbers that the values of `c`, no error among them, are ranked by, and the errors of those that are none: numbers and
    /// amounts are as they are.
    pub(super) fn numbers_to_rank(&mut self, c: Column, n: usize) -> Out<(Column, Option<Errors>)> {
        let plain = match &c.data {
            Data::Nums(..) | Data::Units(..) => true,
            Data::Coded(d, _) => d.len() <= n.saturating_mul(2) && of_numbers(d.all()),
            _ => false,
        };
        match plain {
            true => Ok((c, None)),
            false => Ok(self.applied(&[&c], &rankable(), n)?.split()),
        }
    }

    /// How many rows are before the value of each of `n`, all those of `c`, or (`dense`) how many values: by the codes of a loaded
    /// column whose numbers rise with them, none of which is read. `None`: another column.
    pub(super) fn ranked_by_codes(
        &mut self,
        c: &Column,
        (n, desc): (usize, bool),
        dense: bool,
    ) -> Out<Option<Vec<u32>>> {
        let (Data::Coded(Dict::Model(_, d, _), codes), None) = (&c.data, &c.err) else {
            return Ok(None);
        };
        // (a blank is ranked as zero, and a whole number no double holds as the double nearest it)
        let last = u32::try_from(d.values.len().saturating_sub(1)).unwrap_or(0);
        let exact = [1, last]
            .iter()
            .all(|k| !matches!(V::of_code(&d.values, *k), V::Whole(_)));
        if n < MANY_KEYS.get() || !exact || !d.rises() || self.eng.blank_code_kept(d)? {
            return Ok(None);
        }
        self.step(n.saturating_mul(4), n.saturating_mul(ROW_BYTES))?;
        let last = u64::from(last);
        let key = |i: usize| {
            let own = codes.get(i).copied().map_or(0, u64::from);
            if desc { last.saturating_sub(own) } else { own }
        };
        let told = if dense { Told::Values } else { Told::Rows };
        #[cfg(test)]
        BY_CODES.with(|k| k.set(k.get().saturating_add(1)));
        Ok(placed::before(n, key, Some(last), told))
    }

    /// The rank of each of `n` rows in its part, of `count`, by the values `c` (from the largest where `desc`): the rows before
    /// its value, or (`dense`) the values.
    pub(super) fn counted_ranks(
        &mut self,
        c: &Column,
        (n, desc): (usize, bool),
        (cell, count): (&(dyn Fn(usize) -> usize + Sync), usize),
        dense: bool,
    ) -> Out<Vec<u32>> {
        let by_value = match &c.data {
            Data::Coded(d, codes) if d.len() <= n.saturating_mul(2) && c.err.is_none() => {
                let of = self.order(d.all(), d.len(), desc, BlankAt::Zero)?;
                Some((of, Some(Arc::clone(codes))))
            }
            _ => None,
        };
        let (of, codes) = match by_value {
            Some(made) => made,
            None => (self.order(c, n, desc, BlankAt::Zero)?, None),
        };
        let keys = Keyed { of, codes, out: None };
        self.step(n.saturating_mul(4), n.saturating_mul(ROW_BYTES))?;
        let own = Among { cell, keys: &keys, n };
        if let Some(made) = told_at_once(&own, None, count, dense) {
            return Ok(pool::table(n, |i| made.get(i).map_or(1, |k| k.saturating_add(1))));
        }
        let made = Standing::of(cell, &keys, n, count).asked(cell, &keys, n);
        let one = |i: usize| made.get(i).map_or(0, |b| if dense { b.values } else { b.rows });
        Ok(pool::table(n, |i| one(i).saturating_add(1)))
    }

    /// `RANK.EQ`: the place of a value of each row of `f` among those of a column, a blank where it is none of them.
    pub(super) fn stands(&mut self, s: &Stands, f: &Rc<Frame>) -> Out<Column> {
        let (value, no_value) = self.scalar(&s.value, f)?.split();
        let (asc, no_asc) = self.scalar(&s.asc, f)?.split();
        let rank = rankable();
        let (asked, no_number) = self.applied(&[&value], &rank, f.n)?.split();
        let truths: Kernel = Arc::new(|v| Ok(V::Bool(num(v.get(0)?)?.unwrap_or(0.0) != 0.0)));
        let (asc, not) = self.applied(&[&asc], &truths, f.n)?.split();
        let up = |i: usize| matches!(*asc.get(i), V::Bool(true));
        let mut found: Vec<u32> = vec![0; f.n];
        let home = self.eng.col_table(s.col)?;
        let (groups, map) = self.seeing(f, home)?;
        // the column's numbers, by code or in the rows each cell sees; a blank is none of them
        let number: Kernel = Arc::new(move |v| match v.get(0)? {
            V::Blank => Ok(V::Blank),
            _ => rank(v),
        });
        let by_store = self.values_by_cell(s.col, &groups)?;
        let (c, n, t) = match &by_store {
            Some(_) => {
                let d = self.dict(s.col)?;
                (d.all().clone(), d.len(), None)
            }
            None => {
                let t = self.table(&T::Model(home, false), &groups)?;
                let Some(at) = self.eng.value_cols(home).iter().position(|x| *x == s.col) else {
                    return refuse("RANK.EQ in something other than a column");
                };
                (self.rel_column(&t.rel, at)?, t.rel.n, Some(t))
            }
        };
        let (values, failing) = match &c.data {
            // (numbers are their own already)
            Data::Nums(..) | Data::Units(..) if c.err.is_none() => (c, None),
            _ => self.applied(&[&c], &number, n)?.split(),
        };
        let (err, table) = match &t {
            // (the store is asked of numbers alone)
            None => (None, None),
            Some(t) => {
                let cells = |i: usize| if t.count == 1 { 0 } else { place(&t.cell, i) };
                let own = failing.and_then(|e| t.order.firsts(&e, t.count, cells));
                let err = either(t.err.clone(), own);
                let own = Tables { err, ..t.clone() }.failing(groups.n);
                let of = (t.count > 1).then(|| t.of.clone());
                (
                    own.and_then(|e| match &map {
                        None => e.some(),
                        Some(of) => e.at(of),
                    }),
                    Some(of),
                )
            }
        };
        let cell = |i: usize| match &table {
            None => place(&map, i),
            Some(None) => 0,
            Some(Some(of)) => place(of, place(&map, i)),
        };
        self.step(n.saturating_mul(4), n.saturating_mul(16))?;
        for way in [false, true] {
            if !(0..f.n).any(|i| up(i) == way) {
                continue;
            }
            let [mut keys, asks] = keyed(&values, n, &asked, f.n, !way);
            keys.leave_blanks(&values, n);
            if let Some(made) = by_store
                .as_deref()
                .and_then(|each| few_asked(each, &keys, &cell, &asks, f.n))
            {
                for (i, (slot, b)) in found.iter_mut().zip(&made).enumerate() {
                    if b.held && up(i) == way {
                        *slot = b.rows.saturating_add(1);
                    }
                }
                continue;
            }
            if let Some([one]) = by_store.as_deref() {
                let zero = |_: usize| 0;
                let asks = Among {
                    cell: &zero,
                    keys: &asks,
                    n: f.n,
                };
                // (a blank is none of the values held, and has no key among them)
                if let Some(made) = held_at_once(one, &keys, &asks) {
                    for (i, (slot, k)) in found.iter_mut().zip(&made).enumerate() {
                        if *k != NOT_HELD && up(i) == way {
                            *slot = k.saturating_add(1);
                        }
                    }
                    continue;
                }
            }
            let held = match (&by_store, &t) {
                (Some(each), _) => {
                    let of = |c: usize| each.get(c).cloned().unwrap_or_default();
                    Ok(Standing::of_groups(groups.n, &keys, &of))
                }
                (_, Some(t)) => {
                    let cells = |i: usize| if t.count == 1 { 0 } else { place(&t.cell, i) };
                    let (own, n_asks) = (
                        Among {
                            cell: &cells,
                            keys: &keys,
                            n,
                        },
                        f.n,
                    );
                    let asking = Among {
                        cell: &cell,
                        keys: &asks,
                        n: n_asks,
                    };
                    match few_among(&own, &asking, t.count) {
                        Some(made) => Err(made),
                        None => Ok(Standing::of(&cells, &keys, n, t.count)),
                    }
                }
                _ => return refuse("RANK.EQ in something other than a column"),
            };
            let made = held.map_or_else(|made| made, |held| held.asked(&cell, &asks, f.n));
            for (i, b) in made.iter().enumerate().filter(|(i, b)| b.held && up(*i) == way) {
                if let Some(slot) = found.get_mut(i) {
                    *slot = b.rows.saturating_add(1);
                }
            }
        }
        // (the value, then the order, are told before anything is read; a blank value reads nothing)
        let first = either(either(no_value, no_asc), not);
        let then = either(no_number, err);
        Ok(built(f.n, |i| {
            if let Some(e) = first.as_ref().and_then(|e| e.get(i)) {
                return Err(Arc::clone(e));
            }
            if value.get(i).is_blank() {
                return Ok(V::Blank);
            }
            if let Some(e) = then.as_ref().and_then(|e| e.get(i)) {
                return Err(Arc::clone(e));
            }
            Ok(match found.get(i) {
                None | Some(0) => V::Blank,
                Some(k) => V::Num(f64::from(*k)),
            })
        }))
    }

    /// The values of the numbers of `c` that each row of `f` sees, by code, with the rows of each: from one scan of the store.
    /// `None`: a context that one scan does not answer, or a column of something else.
    fn values_by_cell(&mut self, c: ColId, f: &Rc<Frame>) -> Out<Option<Vec<Counted>>> {
        let ctx = Rc::clone(&f.ctx);
        let plain = ctx.when.is_empty() && ctx.among.is_empty() && ctx.rowed.is_empty() && !ctx.by.is_empty();
        if !plain || !self.eng.col(c)?.only_numbers() {
            return Ok(None);
        }
        let t = self.eng.col_table(c)?;
        let blind = self.blind(f, t)?;
        let (cols, combos, of) = self.cells_seen(f, t, blind.is_none())?;
        let Some(plan) = self.eng.grouped_plan((Agg::Median, c), &ctx.base, &cols, false)? else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(f.n);
        for i in (0..f.n).looking() {
            let hidden = blind.as_ref().and_then(|b| b.get(i)) == Some(&true);
            let group = plan.group_at(&combos, place(&of, i)).filter(|_| !hidden);
            let Some(own) = Engine::codes_held(&plan, group) else {
                return Ok(None);
            };
            self.step(own.len(), own.len().saturating_mul(16))?;
            out.push(own);
        }
        Ok(Some(out))
    }

    /// A percentile of a column of the model in each row of `f`, its place computed or another in each, from the numbers
    /// that the store holds by group. `None`: another question, or a column of something else than numbers.
    pub(super) fn column_at(&mut self, l: &Ordered, f: &Rc<Frame>) -> Out<Option<Column>> {
        let (Read::Nth(up), T::Model(home, false), X::Row(rows, i)) = (l.read, &l.table, &l.body) else {
            return Ok(None);
        };
        if *rows != l.rows {
            return Ok(None);
        }
        let Some(c) = self.eng.value_cols(*home).get(*i).copied() else {
            return Ok(None);
        };
        if !self.eng.col(c)?.only_numbers() {
            return Ok(None);
        }
        let k = match &l.with {
            _ if up == "MEDIANX" => {
                // (the median of whole numbers past what a double holds is told by them, and that of a column with a blank by
                // its rows: the blank is 0)
                if !of_numbers(self.dict(c)?.all()) || self.eng.col(c)?.codes.holds_blank() {
                    return Ok(None);
                }
                Column::constant(V::Num(0.5))
            }
            Some(k) => self.scalar(k, f)?,
            None => return Ok(None),
        };
        let number: Kernel = Arc::new(|v| Ok(V::Num(num(v.get(0)?)?.unwrap_or(0.0))));
        let (k, err) = self.applied(&[&k], &number, f.n)?.split();
        // (a cell without a number is blank whatever is asked of it: any place tells which are)
        let place = |i: usize| match (&err, &*k.get(i)) {
            (Some(e), _) if e.get(i).is_some() => 0.5,
            (_, V::Num(x)) if (0.0..=1.0).contains(x) => *x,
            _ => f64::NAN,
        };
        let mut each: Vec<(u64, Vec<u32>)> = Vec::new();
        let mut known: HashMap<u64, usize> = HashMap::new();
        for i in (0..f.n).looking() {
            let k = place(i).to_bits();
            let at = *known.entry(k).or_insert(each.len());
            match each.get_mut(at) {
                Some((_, rows)) => rows.push(row_number(i)),
                None => each.push((k, vec![row_number(i)])),
            }
        }
        let agg = |k: u64| Agg::Percentile(Nth::new(up, f64::from_bits(k)));
        let made = match each.as_slice() {
            [(k, _)] => self.aggregate(agg(*k), c, f)?,
            _ => match self.each_group_at(&|i| agg(place(i).to_bits()), c, f)? {
                Some(made) => made,
                None if each.len() <= FEW_PLACES.get() => {
                    let mut out: Vec<Result<V, Wrong>> = vec![Ok(V::Blank); f.n];
                    for (k, rows) in &each {
                        let some = Some(Arc::new(rows.clone()));
                        let part = Frame::new(rows.len(), Some((Rc::clone(f), some)), Rc::clone(&f.ctx));
                        let own = self.aggregate(agg(*k), c, &part)?;
                        for (j, i) in rows.iter().enumerate() {
                            if let Some(slot) = out.get_mut(*i as usize) {
                                *slot = own.read(j).map(std::borrow::Cow::into_owned);
                            }
                        }
                    }
                    built(f.n, |i| out.get(i).cloned().unwrap_or(Ok(V::Blank)))
                }
                None => return Ok(None),
            },
        };
        let Some(err) = err else { return Ok(Some(made)) };
        Ok(Some(built(f.n, |i| match (made.read(i), err.get(i)) {
            (Ok(v), Some(e)) if !v.is_blank() => Err(Arc::clone(e)),
            (v, _) => v.map(std::borrow::Cow::into_owned),
        })))
    }

    /// The number at the place that each row of `f` asks for among those of its table, whose rows several of them may share: put in
    /// order once where many places are asked of one, else looked for. `None`: values that are no plain numbers, or an
    /// expression that goes back to the filters around.
    pub(super) fn numbers_at(&mut self, l: &Ordered, with: &Column, f: &Rc<Frame>) -> Out<Option<Column>> {
        let Read::Nth(up) = l.read else { return Ok(None) };
        if let Some(made) = self.nth_by_store((l, up), with, f)? {
            return Ok(Some(made));
        }
        let needs = self.outer(l.rows, |r, n| r.needs_x(&l.body, &HashSet::new(), n));
        if needs.shown {
            return Ok(None);
        }
        let t = self.table(&l.table, f)?;
        let (inner, t) = self.opened_alike(t, l.rows, f, &needs)?;
        let (c, err) = self.scalar(&l.body, &inner)?.split();
        let Some(numbers) = Numbered::of(&c, t.rel.n) else {
            return Ok(None);
        };
        self.step(t.rel.n.saturating_mul(4), t.rel.n.saturating_mul(12))?;
        let rows = lists(&t.cell, t.rel.n, t.count);
        let home = |i: usize| if t.count == 1 { 0 } else { place(&t.of, i) };
        let of: Vec<u32> = (0..f.n).map(|i| row_number(home(i))).collect();
        let asks = lists(&Some(Arc::new(of)), f.n, t.count);
        let one = |k: usize| -> Vec<(u32, Result<V, Wrong>)> {
            let own = list(&asks, k);
            if own.is_empty() {
                return Vec::new();
            }
            let mut xs: Vec<f64> = list(&rows, k)
                .iter()
                .filter_map(|r| numbers.at(*r as usize))
                .collect();
            if up == "MEDIANX" && !xs.is_empty() {
                // (a blank is 0 among numbers)
                xs.resize(list(&rows, k).len(), 0.0);
            }
            let sorted = own.len() > FEW_PLACES.get();
            if sorted {
                let looks = pool::Looks::default();
                xs.sort_unstable_by(|a, b| {
                    looks.step();
                    number_order(*a, *b)
                });
            }
            let mut at = |i: u32| -> Result<V, Wrong> {
                if xs.is_empty() {
                    return Ok(V::Blank);
                }
                let k = match up {
                    "MEDIANX" => 0.5,
                    _ => num(with.read(i as usize)?.as_ref())?.unwrap_or(0.0),
                };
                let nth = Nth::new(up, k);
                let found = if sorted {
                    nth.of_sorted(&xs)
                } else {
                    nth.among(&mut xs)
                };
                found.map(V::Num).ok_or_else(|| sets::out_of_range(up))
            };
            own.iter().map(|i| (*i, at(*i))).collect()
        };
        // (a cell of many rows is every thread's work, one place at a time; the others are shared out)
        let many = |k: usize| {
            list(&rows, k).len() >= MANY_ROWS.get() && (1..=FEW_PLACES.get()).contains(&list(&asks, k).len())
        };
        let mut parts = pool::map(t.count, |k| if many(k) { Vec::new() } else { one(k) })
            .unwrap_or_else(|| (0..t.count).filter(|k| !many(*k)).map(one).collect());
        for k in (0..t.count).filter(|k| many(*k)) {
            let own = list(&rows, k);
            let mut held = numbers.of_rows(own);
            let empty = held.iter().all(Vec::is_empty);
            if up == "MEDIANX" {
                let met: usize = held.iter().map(Vec::len).sum();
                held.push(vec![0.0; own.len().saturating_sub(met)]);
            }
            let mut made = Vec::new();
            for i in list(&asks, k) {
                self.eng.tick(own.len())?;
                // (a cell without a number does not read the place)
                let place = match up {
                    _ if empty => {
                        made.push((*i, Ok(V::Blank)));
                        continue;
                    }
                    "MEDIANX" => Ok(0.5),
                    _ => with
                        .read(*i as usize)
                        .and_then(|k| Ok(num(k.as_ref())?.unwrap_or(0.0))),
                };
                let found = |k: f64| at_once(&held, Nth::new(up, k)).map(V::Num);
                made.push((
                    *i,
                    place.and_then(|k| found(k).ok_or_else(|| sets::out_of_range(up))),
                ));
            }
            parts.push(made);
        }
        let mut out: Vec<Result<V, Wrong>> = vec![Ok(V::Blank); f.n];
        for (i, v) in parts.into_iter().flatten() {
            if let Some(slot) = out.get_mut(i as usize) {
                *slot = v;
            }
        }
        let failing = Tables {
            err: t.with_rows(err),
            ..t
        }
        .failing(f.n);
        let made = built(f.n, |i| out.get(i).cloned().unwrap_or(Ok(V::Blank)));
        Ok(Some(match failing {
            None => made,
            Some(e) => built(f.n, |i| match e.get(i) {
                Some(e) => Err(Arc::clone(e)),
                None => made.read(i).map(std::borrow::Cow::into_owned),
            }),
        }))
    }

    /// [`Run::numbers_at`] of an expression that reads the row alone, over the rows of a table of the model, where all the cells ask
    /// for one place: by the store, in one pass over its blocks. `None`: another question, or the store leaves it.
    fn nth_by_store(
        &mut self,
        (l, up): (&Ordered, &'static str),
        with: &Column,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let place = match (&with.data, up) {
            _ if with.err.is_some() => return Ok(None),
            (_, "MEDIANX") => 0.5,
            (Data::Const(V::Num(k)), _) if (0.0..=1.0).contains(k) => *k,
            _ => return Ok(None),
        };
        let nth = Nth::new(up, place);
        self.by_store(l, f, |eng, of, at, cols, combos| {
            eng.vector_nth(nth, of, at, cols, combos)
        })
    }

    /// What `ask` gives of the expression `l` reads over the rows of a table of the model, in each row of `f`, all of them cells
    /// of one pass of the store: it is given the rows, the expression, their context, the columns of the cells and their codes.
    /// `None`: a context that one pass does not answer, or the store leaves it.
    pub(super) fn by_store(
        &mut self,
        l: &Ordered,
        f: &Rc<Frame>,
        ask: impl FnOnce(
            &mut Engine<'_, '_>,
            (&Expr, &Expr),
            (&super::super::super::Scope, &FCtx),
            &[ColId],
            &Combos,
        ) -> Result<Option<Vec<V>>, Fail>,
    ) -> Out<Option<Column>> {
        let mut src = &l.table;
        while let T::Filter(inner, ..) = src {
            src = inner;
        }
        let (T::Model(home, false), Some(e)) = (src, self.asked.get(&l.rows).cloned()) else {
            return Ok(None);
        };
        let Expr::Call { args, .. } = e.as_ref() else {
            return Ok(None);
        };
        let [Some(rows), Some(body), ..] = args.as_slice() else {
            return Ok(None);
        };
        if !f.ctx.by_value() || !f.ctx.base.rels.is_empty() || self.blind(f, *home)?.is_some() {
            return Ok(None);
        }
        let ctx = Rc::clone(&f.ctx);
        let (cols, combos, of) = self.cells_seen(f, *home, true)?;
        let scope = super::super::super::Scope {
            fc: &ctx.base,
            rc: &[],
            env: &self.env,
        };
        let made = ask(self.eng, (rows, body), (&scope, &ctx.base), &cols, &combos)?;
        let Some(made) = made else { return Ok(None) };
        let made = built(made.len(), |i| Ok(made.get(i).cloned().unwrap_or(V::Blank)));
        Ok(Some(match of {
            None => made,
            Some(of) => made.at(&of),
        }))
    }

    /// `agg(i)` of the column `c` in each row `i` of `f`, all of them read from the groups of one scan. `None`: a context that
    /// one scan does not answer.
    fn each_group_at(&mut self, agg: &dyn Fn(usize) -> Agg, c: ColId, f: &Rc<Frame>) -> Out<Option<Column>> {
        let t = self.eng.col_table(c)?;
        let ctx = Rc::clone(&f.ctx);
        if !ctx.when.is_empty() || !ctx.among.is_empty() || !ctx.rowed.is_empty() || f.n == 0 {
            return Ok(None);
        }
        let blind = self.blind(f, t)?;
        let (cols, combos, of) = match ctx.by.is_empty() {
            true => (
                Vec::new(),
                Rc::new(Combos::filled(0, 1, |_, _| {})),
                Some(Arc::new(vec![0; f.n])),
            ),
            false => self.cells_seen(f, t, blind.is_none())?,
        };
        let plan = match self.eng.vector_plan(agg(0), c, &ctx.base, &cols) {
            Ok(Some(plan)) => plan,
            Err(e) if stops(&e) => return Err(e.into()),
            _ => return Ok(None),
        };
        self.step(f.n, f.n.saturating_mul(32))?;
        let hidden = |i: usize| blind.as_ref().and_then(|b| b.get(i)) == Some(&true);
        let asks: Vec<(Agg, Option<usize>)> = (0..f.n)
            .map(|i| {
                let group = plan.group_at(&combos, place(&of, i));
                (agg(i), group.filter(|_| !hidden(i)))
            })
            .collect();
        let mut out = Vec::with_capacity(f.n);
        let Some(made) = self.eng.groups_at(&plan, &asks)? else {
            return Ok(None);
        };
        for v in made {
            out.push(match v {
                Ok(v) => Ok(v),
                Err(e) => Err(carried(e)?),
            });
        }
        Ok(Some(built(f.n, |i| out.get(i).cloned().unwrap_or(Ok(V::Blank)))))
    }

    /// `f` where a table of the model shows only the rows whose value of the first key may be among the first of some cell, as the
    /// store's counts of each value tell: a filter of the store, so that no list is made of the others. `None`: another first
    /// key, too many values to count, or most of the rows left.
    pub(super) fn first_values(
        &mut self,
        k: &X,
        src: &T,
        own: Rows,
        keys: &[(X, bool)],
        f: &Rc<Frame>,
    ) -> Out<Option<Rc<Frame>>> {
        let (T::Model(home, false), Some((X::Row(rows, i), desc))) = (src, keys.first()) else {
            return Ok(None);
        };
        let Some(c) = self
            .eng
            .value_cols(*home)
            .get(*i)
            .copied()
            .filter(|_| *rows == own)
        else {
            return Ok(None);
        };
        let n = self.eng.rows(*home)?;
        // (a blank is the last one from the largest; from the least it is before the numbers that are counted)
        let counted = *desc || !self.holds_blank(c)?;
        if !counted
            || self
                .dict(c)?
                .len()
                .saturating_mul(f.n)
                .saturating_mul(COUNTS_PER_ROW.get())
                > n
        {
            return Ok(None);
        }
        let (asked, not) = self.asked_rows(k, f)?;
        if not.is_some() {
            return Ok(None);
        }
        let Some(each) = self.values_by_cell(c, f)? else {
            return Ok(None);
        };
        let d = self.dict(c)?;
        let places = self.order(d.all(), d.len(), *desc, BlankAt::First)?;
        let blank: Vec<bool> = (0..d.len()).map(|k| d.get(row_number(k)).is_blank()).collect();
        let place = |k: u32| places.get(k as usize).copied().unwrap_or(u64::MAX);
        let (mut kept, mut left) = (vec![false; d.len()], 0u64);
        let looks = pool::Looks::default();
        for (i, own) in each.into_iter().enumerate() {
            let want = rows_asked(&asked, i) as u64;
            let mut own: Vec<(u32, u64)> = own
                .into_iter()
                .filter(|(k, _)| blank.get(*k as usize) == Some(&false))
                .collect();
            own.sort_unstable_by_key(|(k, _)| {
                looks.step();
                place(*k)
            });
            let (mut met, mut last) = (0u64, None);
            for (k, rows) in own {
                if met >= want && last != Some(place(k)) {
                    break;
                }
                (met, last) = (met.saturating_add(rows), Some(place(k)));
                left = left.saturating_add(rows);
                if let Some(slot) = kept.get_mut(k as usize) {
                    *slot = true;
                }
            }
            // (fewer than wanted: its blanks are among them, or it has no more rows, which is not told here)
            if met < want {
                return Ok(None);
            }
        }
        if left.saturating_mul(COUNTS_PER_ROW.get() as u64 * 4) > n as u64 {
            return Ok(None);
        }
        let codes: Vec<u32> = (0u32..).zip(&kept).filter(|(_, k)| **k).map(|(k, _)| k).collect();
        let filter = self.eng.codes_filter(c, &codes)?;
        let mut under = f.ctx.child();
        under.base.filters.push(filter);
        Ok(Some(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(under))))
    }

    /// The rows of `TOPNSKIP` for each row of `f`: those of its table between two places.
    pub(super) fn paged(&mut self, p: &Paged, f: &Rc<Frame>) -> Out<Tables> {
        // (rows that the keys do not all tell apart are told by their place; those of a grouping are by its columns)
        let own = |x: &X| matches!(x, X::Row(r, _) if *r == p.rows);
        let told = match &p.table {
            T::Cells(c) => (0..c.groups.len())
                .all(|g| (p.keys.iter()).any(|(x, _)| own(x) && matches!(x, X::Row(_, i) if *i == g))),
            _ => false,
        };
        let around = std::mem::replace(&mut self.in_turn, !told);
        // (more rows like the last one than are found with a page are all found the second time)
        let mut made = Ok(None);
        for cut in [true, false] {
            made = self.paged_so(p, cut, f);
            if !matches!(made, Ok(None)) {
                break;
            }
        }
        self.in_turn = around;
        made?.map_or_else(|| refuse("a page whose rows are not found"), Ok)
    }

    /// [`Run::paged`], the rows that tie with the last one being, where `cut`, those alone that the store finds with the page. `None`:
    /// more of them are to be looked at.
    fn paged_so(&mut self, p: &Paged, cut: bool, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let (take, no_take) = self.asked_rows(&p.take, f)?;
        let (skip, no_skip) = self.asked_rows(&p.skip, f)?;
        // (rows with equal keys: as the evaluator reads them, or the other way round under a descending first key)
        let turned = p.keys.first().is_some_and(|(_, desc)| *desc);
        let (t, before, more) = match self.page_held(p, (&take, &skip, cut.then_some(turned)), f)? {
            Some(held) => held,
            None => (self.table(&p.table, f)?, 0, false),
        };
        let needs = self.outer(p.rows, |r, n| {
            r.needs_x(&p.take, &HashSet::new(), n);
            r.needs_x(&p.skip, &HashSet::new(), n);
            p.keys.iter().for_each(|(x, _)| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened(t, p.rows, f, &needs)?;
        let (mut cols, mut failing) = (Vec::with_capacity(p.keys.len()), None);
        for (x, desc) in &p.keys {
            let (c, err) = self.scalar(x, &inner)?.split();
            failing = either(failing, err);
            cols.push((c, *desc));
        }
        let n = t.rel.n;
        let err = t.with_rows(failing);
        let stands: Option<Vec<u32>> = match &t.order {
            Order::Same => None,
            order => {
                self.step(n, n.saturating_mul(24))?;
                let mut rows: Vec<u32> = (0..n).map(row_number).collect();
                order.sort(&mut rows);
                let mut stands = vec![0u32; n];
                for (place, r) in rows.iter().enumerate().looking() {
                    if let Some(slot) = stands.get_mut(*r as usize) {
                        *slot = row_number(place);
                    }
                }
                Some(stands)
            }
        };
        let stand = |r: u32| {
            let own = match &stands {
                None => r,
                Some(s) => s.get(r as usize).copied().unwrap_or(r),
            };
            if turned { !own } else { own }
        };
        // of one table, the rows that hold the page first: a key is read for those alone that tie on the ones before
        let ends = |c: usize| {
            let (skip, take) = (rows_asked(&skip, c).saturating_sub(before), rows_asked(&take, c));
            (skip, if take == 0 { 0 } else { skip.saturating_add(take) })
        };
        let mut left: Map = None;
        if t.count == 1 && !cols.is_empty() {
            let (_, end) = ends(0);
            let rows = self.first_of_all(&cols, n, end)?;
            if rows.len() < n {
                for (c, _) in &mut cols {
                    *c = c.at(&rows);
                }
                left = Some(Arc::new(rows));
            }
        }
        let some = left.as_ref().map_or(n, |r| r.len());
        let mut keys = Vec::with_capacity(cols.len());
        for (c, desc) in &cols {
            keys.push(self.order(c, some, *desc, BlankAt::First)?);
        }
        let tied = |a: u32, b: u32| {
            let of = |k: &Vec<u64>, r: u32| k.get(r as usize).copied().unwrap_or(0);
            keys.iter()
                .map(|k| of(k, a).cmp(&of(k, b)))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        let row = |i: u32| row_number(place(&left, i as usize));
        let cmp = |a: &u32, b: &u32| tied(*a, *b).then_with(|| stand(row(*a)).cmp(&stand(row(*b))));
        self.step(some.saturating_mul(2), some.saturating_mul(8))?;
        let own = lists(if left.is_some() { &None } else { &t.cell }, some, t.count);
        // the page of each table in its order, then the rows that tie with its last one
        let page = |c: usize| -> (Vec<u32>, Vec<u32>) {
            let looks = pool::Looks::default();
            let cmp = |a: &u32, b: &u32| {
                looks.step();
                cmp(a, b)
            };
            let mut rows = list(&own, c).to_vec();
            let (skip, end) = ends(c);
            if skip > 0 {
                if skip >= rows.len() {
                    return (Vec::new(), Vec::new());
                }
                rows.select_nth_unstable_by(skip, cmp);
                rows.drain(..skip);
            }
            let take = end.saturating_sub(skip);
            if take == 0 {
                return (Vec::new(), Vec::new());
            }
            let mut ties = Vec::new();
            if take < rows.len() {
                let (_, last, after) = rows.select_nth_unstable_by(take.saturating_sub(1), cmp);
                let last = *last;
                ties = after.iter().copied().filter(|r| tied(*r, last).is_eq()).collect();
                rows.truncate(take);
            }
            rows.sort_unstable_by(cmp);
            (rows, ties)
        };
        let pages = super::super::cols::collected(t.count, page);
        let (mut rows, mut cell) = (Vec::new(), Vec::new());
        for (c, (own, mut ties)) in pages.into_iter().enumerate() {
            rows.extend(own.iter().map(|r| row(*r)));
            if !ties.is_empty() && !p.exact {
                if !p.tied {
                    // (rows like the last one in every column come along)
                    let like = match rows.last().copied() {
                        Some(last) => self.like_the(last, &mut ties, (&t.rel, &row), &cmp)?,
                        None => 0,
                    };
                    if more && like == ties.len() {
                        return Ok(None);
                    }
                    rows.extend(ties.iter().take(like).map(|r| row(*r)));
                } else {
                    rows.extend(ties.iter().map(|r| row(*r)));
                }
            }
            cell.resize(rows.len(), row_number(c));
        }
        let made = Tables {
            rel: self.rel_at(&t.rel, &Some(Arc::new(rows)))?,
            cell: (t.count > 1).then(|| Arc::new(cell)),
            count: t.count,
            of: t.of.clone(),
            err,
            order: Order::Same,
        };
        if no_take.is_none() && no_skip.is_none() && !p.tied {
            return Ok(Some(made));
        }
        // the rows asked for, then those skipped, then that none can be where ties are kept, then the table's error or a key's
        let own = made.failing(f.n);
        let several = p.tied.then(|| {
            let why = "TOPNSKIP(): rows cannot be skipped when ties are kept (DENSE, or an order key that is not a column)";
            let whole = Column::failed(Wrong::new(Fail::dax(why)), f.n);
            let some = built(f.n, |i| match rows_asked(&skip, i) {
                0 => Ok(V::Blank),
                _ => whole.read(i).map(std::borrow::Cow::into_owned),
            });
            some.err
        });
        let said = either(either(either(no_take, no_skip), several.flatten()), own);
        Ok(Some(Tables { err: None, ..made }.after(said, f.n)))
    }

    /// How many of `ties`, in the order `cmp`, are like the row `last` of the relation in every column, `row` being the row of each:
    /// these, and some after, are put first in that order. The others are in none.
    fn like_the(
        &mut self,
        last: u32,
        ties: &mut [u32],
        (r, row): (&Rel, &dyn Fn(u32) -> u32),
        cmp: &impl Fn(&u32, &u32) -> std::cmp::Ordering,
    ) -> Out<usize> {
        let looks = pool::Looks::default();
        let cmp = |a: &u32, b: &u32| {
            looks.step();
            cmp(a, b)
        };
        let mut like = 0usize;
        let mut next = LOOKED.get();
        let mut left = ties;
        while !left.is_empty() {
            let many = next.min(left.len());
            if many < left.len() {
                left.select_nth_unstable_by(many.saturating_sub(1), cmp);
            }
            let (some, rest) = std::mem::take(&mut left).split_at_mut(many);
            some.sort_unstable_by(cmp);
            let rows: Vec<u32> = std::iter::once(last)
                .chain(some.iter().map(|t| row(*t)))
                .collect();
            let n = rows.len();
            let few = self.rel_at(r, &Some(Arc::new(rows)))?;
            let mut same = some.len();
            for i in 0..self.width(&few) {
                let c = self.rel_column(&few, i)?;
                let Some((of, _)) = self.numbers_told(&c, n)? else {
                    continue;
                };
                let first = of.first();
                same = same.min(of.iter().skip(1).take_while(|k| Some(*k) == first).count());
            }
            like = like.saturating_add(same);
            if same < some.len() {
                break;
            }
            left = rest;
            next = next.saturating_mul(8);
        }
        Ok(like)
    }
}
