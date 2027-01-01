//! How many members are in sets made of others, for every cell at once (`docs/dev/engine.md`, "Members of a
//! period"): those a cell sees and an earlier one does not, those of both, those whose own number is within the
//! cell's
//! limits. The members of each group of a scan are bits; a set is the union of some groups, and what is asked of the sets is
//! worked out word by word. The members are taken a stretch at a time, small enough for a processor's cache, so that lists of
//! members ([`SparseDistinct`]) are only ever bits for one stretch.
//!
//! Role: count value cell (fast-path)

use super::{Distinct, SparseDistinct, pool, wide};
use bicraft_env::seams::Seam;

/// Words of a stretch of members: 32,768 of them.
const STRETCH: Seam = Seam::new("scan::membersets::STRETCH", 1 << 9);

/// Words gone through in the time one member of a list is judged, about.
const A_MEMBER: Seam = Seam::new("scan::membersets::A_MEMBER", 16);

/// The members of the groups of a scan.
#[derive(Clone, Copy)]
pub enum Groups<'a> {
    Bits(&'a Distinct),
    Lists(&'a SparseDistinct),
}

/// Groups of a scan as far from one another as each is from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Every {
    pub first: u32,
    pub step: i64,
    pub count: u32,
}

impl Every {
    /// The groups from the one at `from` on.
    fn groups(self, from: u32) -> impl Iterator<Item = u32> {
        let at = move |k: u32| i64::from(self.first).saturating_add(i64::from(k).saturating_mul(self.step));
        (from..self.count).map(move |k| u32::try_from(at(k)).unwrap_or(u32::MAX))
    }

    /// Whether the groups of `had` are the first ones of these.
    fn goes_on(self, had: Every) -> bool {
        self.first == had.first && had.count <= self.count && (had.count < 2 || self.step == had.step)
    }
}

/// The set that each cell has: the union of the groups `held[first[i]..first[i + 1]]` of its scan.
pub struct SetOf<'a> {
    pub of: Groups<'a>,
    pub first: Vec<u32>,
    pub held: Vec<Every>,
}

/// Members whose number is within the limits of each cell, both of them kept: `numbers` by member (NaN: within none).
pub struct Within {
    pub numbers: Vec<f64>,
    pub limits: Vec<(f64, f64)>,
}

/// What is made of the sets, one step after another: the last two made are taken together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The set of this place.
    Set(usize),
    /// The members within the limits of this place.
    Within(usize),
    Both,
    /// The first without the second.
    Without,
    Either,
}

/// The limits of the cells as places among the different ones there are: a member is between two of them.
struct Ranked<'a> {
    numbers: &'a [f64],
    /// The least limits and what follows the greatest ones, sorted, each once.
    cuts: Vec<f64>,
    /// The stretch of cuts of each cell: a member of cut `k` is in where `from <= k < to`.
    cells: Vec<(u32, u32)>,
    /// The cut of each whole number from `least` on, when they are near one another.
    by_place: Option<(f64, Vec<u32>)>,
}

/// Whole numbers looked up by their place, at most.
const PLACES: f64 = 65_536.0;

impl<'a> Ranked<'a> {
    fn new(w: &'a Within) -> Ranked<'a> {
        let mut cuts: Vec<f64> = Vec::with_capacity(w.limits.len().saturating_mul(2));
        for (lo, hi) in w.limits.iter().filter(|(lo, hi)| lo <= hi) {
            cuts.push(*lo);
            cuts.push(hi.next_up());
        }
        cuts.sort_unstable_by(f64::total_cmp);
        // (zero and minus zero are one number)
        cuts.dedup_by(|a, b| a == b);
        let at = |x: f64| narrow(cuts.partition_point(|c| *c < x));
        let cells = w.limits.iter().map(|(lo, hi)| match lo <= hi {
            // (cut `k` is of the numbers from `cuts[k - 1]` on, before `cuts[k]`)
            // (nothing follows an infinity: it is within too)
            true if *hi == f64::INFINITY => (at(*lo).saturating_add(1), narrow(cuts.len()).saturating_add(1)),
            true => (at(*lo).saturating_add(1), at(hi.next_up()).saturating_add(1)),
            false => (0, 0),
        });
        let cells = cells.collect();
        let whole = |x: &f64| *x == x.trunc();
        let ends = w.numbers.iter().filter(|x| !x.is_nan());
        let (least, most) = ends.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
            (a.min(*x), b.max(*x))
        });
        let near = least <= most && most - least < PLACES && whole(&least);
        let by_place = near.then(|| {
            let cut = |i: usize| narrow(cuts.partition_point(|c| *c <= least + i as f64));
            (least, (0..=(most - least) as usize).map(cut).collect())
        });
        Ranked {
            numbers: &w.numbers,
            cuts,
            cells,
            by_place,
        }
    }

    /// Between which cuts `x` is; `None`: no number.
    #[inline]
    fn cut(&self, x: f64) -> Option<u32> {
        if x.is_nan() {
            return None;
        }
        if let Some((least, of)) = &self.by_place
            && x == x.trunc()
            && let Some(k) = of.get((x - least) as usize)
        {
            return Some(*k);
        }
        Some(narrow(self.cuts.partition_point(|c| *c <= x)))
    }
}

fn narrow(x: usize) -> u32 {
    u32::try_from(x).unwrap_or(u32::MAX)
}

/// The members of a stretch by the cut they are in, and those between the cuts of the last cell asked.
struct Between {
    /// Where the members of each cut start, and the members, by their place in the stretch.
    first: Vec<u32>,
    members: Vec<u16>,
    at: (u32, u32),
    bits: Vec<u64>,
}

impl Between {
    fn new(r: &Ranked<'_>, from: usize, words: usize) -> Between {
        let numbers = r.numbers.get(from.saturating_mul(64)..).unwrap_or(&[]);
        let numbers = numbers.get(..words.saturating_mul(64)).unwrap_or(numbers);
        let cuts: Vec<Option<u32>> = numbers.iter().map(|x| r.cut(*x)).collect();
        let mut first = vec![0u32; r.cuts.len().saturating_add(2)];
        for k in cuts.iter().flatten() {
            if let Some(n) = first.get_mut((*k as usize).saturating_add(1)) {
                *n = n.saturating_add(1);
            }
        }
        let mut sum = 0u32;
        for n in &mut first {
            sum = sum.saturating_add(*n);
            *n = sum;
        }
        let mut next = first.clone();
        let mut members = vec![0u16; sum as usize];
        for (m, k) in (0u16..=u16::MAX).zip(&cuts) {
            let Some(at) = k.and_then(|k| next.get_mut(k as usize)) else {
                continue;
            };
            if let Some(slot) = members.get_mut(*at as usize) {
                *slot = m;
            }
            *at = at.saturating_add(1);
        }
        Between {
            first,
            members,
            at: (0, 0),
            bits: vec![0; words],
        }
    }

    /// The members of the cuts `from..to` are in where they were not, and out where they were.
    fn turn(&mut self, from: u32, to: u32) {
        let at = |k: u32| {
            self.first
                .get(k as usize)
                .map_or(self.members.len(), |x| *x as usize)
        };
        let of = self.members.get(at(from)..at(to)).unwrap_or(&[]);
        for m in of {
            if let Some(w) = self.bits.get_mut(usize::from(*m) / 64) {
                *w ^= 1u64 << (*m % 64);
            }
        }
    }

    /// The members between the cuts `to`: those of the last ones with what is between the two.
    fn go(&mut self, to: (u32, u32)) -> &[u64] {
        let was = std::mem::replace(&mut self.at, to);
        let apart = to.0 >= was.1 || was.0 >= to.1;
        if apart {
            self.turn(was.0, was.1);
            self.turn(to.0, to.1);
        } else {
            self.turn(was.0.min(to.0), was.0.max(to.0));
            self.turn(was.1.min(to.1), was.1.max(to.1));
        }
        &self.bits
    }
}

/// The union of the groups of the last cell asked, in a stretch.
struct Union {
    /// The cell its groups are those of.
    of: Option<usize>,
    bits: Vec<u64>,
}

impl SetOf<'_> {
    /// The groups of cell `i`.
    fn groups(&self, i: usize) -> &[Every] {
        let at = |i: usize| self.first.get(i).map(|x| *x as usize);
        match (at(i), at(i.saturating_add(1))) {
            (Some(a), Some(b)) => self.held.get(a..b).unwrap_or(&[]),
            _ => &[],
        }
    }

    /// Adds the members of group `g`, in the words from `from` on, to `bits`.
    fn add(&self, g: u32, from: usize, bits: &mut [u64]) {
        match self.of {
            Groups::Bits(d) => {
                let start = (g as usize).saturating_mul(d.words()).saturating_add(from);
                super::distinct::add_bits(bits, d.bits.get(start..).unwrap_or(&[]));
            }
            Groups::Lists(d) => {
                let first = narrow(from.saturating_mul(64));
                // (they end where the words do: no second search)
                for m in listed_from(d, g, from) {
                    let m = m.wrapping_sub(first) as usize;
                    let Some(w) = bits.get_mut(m / 64) else {
                        break;
                    };
                    *w |= 1u64 << (m % 64);
                }
            }
        }
    }

    /// The members of cell `i` in the words from `from` on: those of the last cell asked and the groups that follow, where
    /// its groups are the first ones of this one's.
    fn go(&self, u: &mut Union, i: usize, from: usize) {
        let had = u.of.map_or(&[][..], |i| self.groups(i));
        let more = more(had, self.groups(i));
        if more.is_none() {
            u.bits.fill(0);
        }
        let (skipped, first) = more.unwrap_or((0, 0));
        for (k, all) in self.groups(i).iter().skip(skipped).enumerate() {
            for g in all.groups(if k == 0 { first } else { 0 }) {
                self.add(g, from, &mut u.bits);
            }
        }
        u.of = Some(i);
    }

    /// The words gone through to have the members of the cells one after the other in the order `order`, about: each member of a list
    /// is put in its place.
    fn gone_through(&self, order: &[u32], words: usize) -> usize {
        let Groups::Lists(d) = self.of else {
            return self.added(order).saturating_mul(words);
        };
        let mut had: &[Every] = &[];
        order.iter().fold(0usize, |n, i| {
            let groups = self.groups(*i as usize);
            let more = more(had, groups);
            had = groups;
            let (skipped, first) = more.unwrap_or((0, 0));
            let cleared = if more.is_none() { words } else { 0 };
            let added = groups.iter().skip(skipped).enumerate();
            let added = added.flat_map(|(k, all)| all.groups(if k == 0 { first } else { 0 }));
            let added = added.fold(0usize, |n, g| n.saturating_add(d.group(g as usize).len()));
            n.saturating_add(cleared)
                .saturating_add(added.saturating_mul(A_MEMBER.get()))
        })
    }

    /// How many groups are added when the cells are asked in the order `order`.
    fn added(&self, order: &[u32]) -> usize {
        let mut had: &[Every] = &[];
        order.iter().fold(0usize, |n, i| {
            let groups = self.groups(*i as usize);
            let (skipped, first) = more(had, groups).unwrap_or((0, 0));
            had = groups;
            let all = groups.iter().skip(skipped).map(|g| g.count as usize);
            n.saturating_add(all.sum::<usize>())
                .saturating_sub(first as usize)
        })
    }
}

/// How many of `all` are in `had` whole, and how many groups of the next one, where `had` is the first groups of `all`.
fn more(had: &[Every], all: &[Every]) -> Option<(usize, u32)> {
    let Some((last, whole)) = had.split_last() else {
        return Some((0, 0));
    };
    let next = all.get(whole.len())?;
    (all.starts_with(whole) && next.goes_on(*last)).then_some((whole.len(), last.count))
}

/// The members of group `g` of `d` from the word `from` on, in order.
fn listed_from(d: &SparseDistinct, g: u32, from: usize) -> &[u32] {
    let all = d.group(g as usize);
    let first = from.saturating_mul(64);
    all.get(all.partition_point(|m| (*m as usize) < first)..)
        .unwrap_or(&[])
}

/// Those of them in the `words` words from there on.
fn listed(d: &SparseDistinct, g: u32, from: usize, words: usize) -> &[u32] {
    let all = listed_from(d, g, from);
    let to = from.saturating_add(words).saturating_mul(64);
    all.get(..all.partition_point(|m| (*m as usize) < to))
        .unwrap_or(all)
}

/// The members of a cell taken from the list of its one group, and what each is judged by: the steps are a set, then others
/// that it is kept to or away from.
struct Few<'a> {
    first: &'a SetOf<'a>,
    members: &'a SparseDistinct,
    tests: Vec<(Step, bool)>,
}

impl<'a> Few<'a> {
    /// `None`: the steps make something else, or a cell has members of several groups.
    fn of(sets: &'a [SetOf<'a>], within: &[Within], steps: &[Step], order: &[u32]) -> Option<Few<'a>> {
        let (Step::Set(k), rest) = steps.split_first()? else {
            return None;
        };
        let first = sets.get(*k)?;
        let Groups::Lists(members) = first.of else {
            return None;
        };
        let (pairs, []) = rest.as_chunks::<2>() else {
            return None;
        };
        let mut tests = Vec::with_capacity(pairs.len());
        for [what, how] in pairs {
            let there = match what {
                Step::Set(k) => *k < sets.len(),
                Step::Within(k) => *k < within.len(),
                _ => false,
            };
            match how {
                Step::Both if there => tests.push((*what, true)),
                Step::Without if there => tests.push((*what, false)),
                _ => return None,
            }
        }
        let one = |i: &u32| {
            let groups = first.groups(*i as usize).iter();
            groups.fold(0u64, |n, g| n.saturating_add(u64::from(g.count))) <= 1
        };
        (!tests.is_empty() && order.iter().all(one)).then_some(Few {
            first,
            members,
            tests,
        })
    }

    /// The group of cell `i`, when it has one.
    fn group(&self, i: usize) -> Option<u32> {
        let mut groups = self.first.groups(i).iter().flat_map(|g| g.groups(0));
        groups.next()
    }

    /// The words gone through in the time that all this takes, about.
    fn words(&self, sets: &[SetOf<'_>], order: &[u32], words: usize) -> usize {
        let own = order.iter().filter_map(|i| self.group(*i as usize));
        let own = own.fold(0usize, |n, g| {
            n.saturating_add(self.members.group(g as usize).len())
        });
        let judged = own
            .saturating_mul(self.tests.len())
            .saturating_mul(A_MEMBER.get());
        let others = self.tests.iter().filter_map(|(what, _)| match what {
            Step::Set(k) => sets.get(*k),
            _ => None,
        });
        others.fold(judged, |n, s| n.saturating_add(s.gone_through(order, words)))
    }

    /// How many members of each of the cells `order` pass, of the `n` words of them from `from` on.
    fn count(
        &self,
        sets: &[SetOf<'_>],
        within: &[Within],
        order: &[u32],
        (from, n): (usize, usize),
    ) -> Vec<u32> {
        let mut unions: Vec<Union> = self
            .tests
            .iter()
            .map(|(what, _)| Union {
                of: None,
                bits: match what {
                    Step::Set(_) => vec![0; n],
                    _ => Vec::new(),
                },
            })
            .collect();
        let start = narrow(from.saturating_mul(64));
        let mut left: Vec<u32> = Vec::new();
        let each = order.iter().map(|i| {
            let i = *i as usize;
            let own = self
                .group(i)
                .map_or(&[][..], |g| listed(self.members, g, from, n));
            if own.is_empty() {
                return 0;
            }
            left.clear();
            left.extend_from_slice(own);
            for ((what, kept), u) in self.tests.iter().zip(&mut unions) {
                match what {
                    Step::Set(k) => {
                        if let Some(s) = sets.get(*k) {
                            s.go(u, i, from);
                        }
                        let has = |m: u32| {
                            let m = m.wrapping_sub(start) as usize;
                            u.bits.get(m / 64).is_some_and(|w| w >> (m % 64) & 1 != 0)
                        };
                        left.retain(|m| has(*m) == *kept);
                    }
                    Step::Within(k) => {
                        let w = within.get(*k);
                        let of = w.and_then(|w| Some((&w.numbers, *w.limits.get(i)?)));
                        let has = |m: u32| {
                            of.is_some_and(|(numbers, (lo, hi))| {
                                numbers.get(m as usize).is_some_and(|x| lo <= *x && *x <= hi)
                            })
                        };
                        left.retain(|m| has(*m) == *kept);
                    }
                    _ => {}
                }
            }
            narrow(left.len())
        });
        each.collect()
    }
}

/// How many words of members [`count`] goes through for the cells in the order `order`, about.
pub fn words(sets: &[SetOf<'_>], within: &[Within], steps: &[Step], order: &[u32], card: usize) -> usize {
    let all = words_of_all(sets, within, steps, order, card);
    match Few::of(sets, within, steps, order) {
        Some(few) => all.min(few.words(sets, order, card.max(1).div_ceil(64))),
        None => all,
    }
}

/// [`words`] when every word of the members is gone through for each cell.
fn words_of_all(sets: &[SetOf<'_>], within: &[Within], steps: &[Step], order: &[u32], card: usize) -> usize {
    let words = card.max(1).div_ceil(64);
    let each = order.len().saturating_mul(steps.len());
    let sets = sets.iter().fold(each, |n, s| n.saturating_add(s.added(order)));
    // (a member goes in and out as often as the limits go over all of them)
    let turns = within.iter().fold(0f64, |n, w| {
        let mut all: Vec<f64> = w
            .limits
            .iter()
            .flat_map(|(a, b)| [*a, *b])
            .filter(|x| x.is_finite())
            .collect();
        all.sort_unstable_by(f64::total_cmp);
        all.dedup();
        let at = |x: f64| all.partition_point(|c| *c < x) as f64;
        let ends: Vec<(f64, f64)> = order
            .iter()
            .filter_map(|i| w.limits.get(*i as usize))
            .filter(|(a, b)| a <= b)
            .map(|(a, b)| (at(*a), at(*b)))
            .collect();
        let moved = ends.windows(2).map(|w| match w {
            [a, b] => (a.0 - b.0).abs() + (a.1 - b.1).abs(),
            _ => 0.0,
        });
        n + (moved.sum::<f64>() + all.len() as f64) / all.len().max(1) as f64
    });
    let turned = (turns * card as f64) as usize;
    sets.saturating_mul(words).saturating_add(turned)
}

/// The number of members that `steps` leave in each cell, by its number, of those that `order` asks for in turn, each once;
/// members are numbered below `card`, alike in every set. `None`: the steps do not make one set, or a thread failed.
pub fn count(
    sets: &[SetOf<'_>],
    within: &[Within],
    steps: &[Step],
    order: &[u32],
    card: usize,
) -> Option<Vec<u64>> {
    let depth = steps.iter().try_fold((0usize, 0usize), |(now, most), s| {
        let now = match s {
            Step::Set(k) if *k < sets.len() => now.checked_add(1)?,
            Step::Within(k) if *k < within.len() => now.checked_add(1)?,
            Step::Both | Step::Without | Step::Either if now >= 2 => now - 1,
            _ => return None,
        };
        Some((now, most.max(now)))
    });
    let (1, depth) = depth? else {
        return None;
    };
    let words = card.max(1).div_ceil(64);
    // (the few members of each cell, where that is less than the words of all)
    let few = Few::of(sets, within, steps, order)
        .filter(|f| f.words(sets, order, words) < words_of_all(sets, within, steps, order, card));
    if let Some(few) = few {
        let each = words
            .div_ceil(super::configured_threads().max(1))
            .max(STRETCH.get());
        return added(order, words.div_ceil(each), |t| {
            let from = t.saturating_mul(each);
            few.count(sets, within, order, (from, words.saturating_sub(from).min(each)))
        });
    }
    let ranked: Vec<Ranked<'_>> = within.iter().map(Ranked::new).collect();
    let tasks = words.div_ceil(STRETCH.get());
    let part = |t: usize| {
        let from = t.saturating_mul(STRETCH.get());
        let n = words.saturating_sub(from).min(STRETCH.get());
        let mut unions: Vec<Union> = sets
            .iter()
            .map(|_| Union {
                of: None,
                bits: vec![0; n],
            })
            .collect();
        let mut between: Vec<Between> = ranked.iter().map(|r| Between::new(r, from, n)).collect();
        let mut made = vec![vec![0u64; n]; depth];
        let mut out = vec![0u32; order.len()];
        for (slot, i) in out.iter_mut().zip(order) {
            let i = *i as usize;
            let mut top = 0usize;
            for s in steps {
                match s {
                    Step::Set(k) => {
                        if let (Some(s), Some(u), Some(to)) =
                            (sets.get(*k), unions.get_mut(*k), made.get_mut(top))
                        {
                            s.go(u, i, from);
                            to.copy_from_slice(&u.bits);
                        }
                        top += 1;
                    }
                    Step::Within(k) => {
                        let cell = ranked.get(*k).and_then(|r| r.cells.get(i));
                        if let (Some(b), Some(to), Some(cell)) =
                            (between.get_mut(*k), made.get_mut(top), cell)
                        {
                            to.copy_from_slice(b.go(*cell));
                        }
                        top += 1;
                    }
                    Step::Both | Step::Without | Step::Either => {
                        top -= 1;
                        if let Some((a, b)) = made.split_at_mut_checked(top)
                            && let (Some(a), Some(b)) = (a.last_mut(), b.first())
                        {
                            join(*s, a, b);
                        }
                    }
                }
            }
            let left = made.first().map_or(0, |m| super::distinct::ones(m));
            *slot = u32::try_from(left).unwrap_or(u32::MAX);
        }
        out
    };
    added(order, tasks, part)
}

/// What `part` counts for each cell of `order` in the stretches there are, added up, by the number of the cell. `None`: a thread
/// failed.
fn added(order: &[u32], tasks: usize, part: impl Fn(usize) -> Vec<u32> + Sync) -> Option<Vec<u64>> {
    // (some of the cells may be asked alone: each has its own place)
    let cells = order.iter().max().map_or(0, |i| (*i as usize).saturating_add(1));
    let mut all = vec![0u64; cells];
    // (a few stretches for each thread at a time: a count for each cell and stretch is held)
    let at_once = super::configured_threads().saturating_mul(4).max(1);
    for first in (0..tasks).step_by(at_once) {
        let n = at_once.min(tasks - first);
        for counts in pool::map(n, |t| part(first + t))? {
            for (i, k) in order.iter().zip(counts) {
                if let Some(slot) = all.get_mut(*i as usize) {
                    *slot = slot.saturating_add(u64::from(k));
                }
            }
        }
    }
    Some(all)
}

/// `a` and `b` taken together as `how` says, in the place of `a`.
fn join(how: Step, a: &mut [u64], b: &[u64]) {
    #[inline(always)]
    fn each(a: &mut [u64], b: &[u64], f: impl Fn(u64, u64) -> u64) {
        for (a, b) in a.iter_mut().zip(b) {
            *a = f(*a, *b);
        }
    }
    wide(
        #[inline(always)]
        || match how {
            Step::Both => each(a, b, |a, b| a & b),
            Step::Without => each(a, b, |a, b| a & !b),
            _ => each(a, b, |a, b| a | b),
        },
    );
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn drawn(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// Bits and lists of the same members give what going through the members gives, over several stretches.
    #[test]
    fn every_step_is_what_the_members_one_by_one_give() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let (card, groups, cells) = (STRETCH.get() * 64 * 2 + 77, 7usize, 9usize);
        let mut bits = Distinct::new(groups, card, usize::MAX).unwrap();
        let words = bits.words();
        let mut lists = SparseDistinct {
            card,
            offsets: vec![0],
            codes: Vec::new(),
            ids: false,
        };
        for g in 0..groups {
            for m in 0..card {
                if drawn(&mut seed) % 5 < 2 {
                    bits.bits[g * words + m / 64] |= 1 << (m % 64);
                    lists.codes.push(m as u32);
                }
            }
            lists.offsets.push(lists.codes.len());
        }
        let has = |g: u32, m: usize| bits.bits[g as usize * words + m / 64] >> (m % 64) & 1 != 0;
        // the first groups of a cell, as of all the days before, or any
        let runs = |seed: &mut u64| {
            let (mut first, mut held) = (vec![0u32], Vec::new());
            for _ in 0..cells {
                let to = drawn(seed) % (groups as u64 + 1);
                let from = if drawn(seed).is_multiple_of(2) { 0 } else { to / 2 };
                let every = |first: u64, step: i64, count: u64| Every {
                    first: first as u32,
                    step,
                    count: count as u32,
                };
                // (at once, or one and then every second one)
                if drawn(seed) % 3 > 1 {
                    held.push(every(from, 1, to - from));
                } else if !drawn(seed).is_multiple_of(2) {
                    held.push(every(groups as u64 - 1, -1, to));
                } else {
                    held.push(every(from, 0, (to - from).min(1)));
                    held.push(every(from, 2, (to - from).div_ceil(2)));
                }
                first.push(held.len() as u32);
            }
            (first, held)
        };
        let (a, b) = (runs(&mut seed), runs(&mut seed));
        for halves in [false, true] {
            let number = |x: u64| match x % 41 {
                40 => f64::NAN,
                x if halves => x as f64 / 2.0 - 3.0,
                x => x as f64 - 3.0,
            };
            let numbers: Vec<f64> = (0..card).map(|_| number(drawn(&mut seed))).collect();
            let limits: Vec<(f64, f64)> = (0..cells)
                .map(|i| match i % 4 {
                    0 => (f64::NEG_INFINITY, (drawn(&mut seed) % 40) as f64),
                    1 => ((drawn(&mut seed) % 40) as f64 - 0.5, f64::INFINITY),
                    2 => (5.0, 4.0),
                    _ => (-0.0, (drawn(&mut seed) % 20) as f64),
                })
                .collect();
            let steps = [
                Step::Set(0),
                Step::Set(1),
                Step::Without,
                Step::Within(0),
                Step::Both,
            ];
            let either = [
                Step::Set(0),
                Step::Set(1),
                Step::Both,
                Step::Within(0),
                Step::Either,
            ];
            let order: Vec<u32> = (0..cells as u32).rev().collect();
            for of in [Groups::Bits(&bits), Groups::Lists(&lists)] {
                let set = |(first, held): &(Vec<u32>, Vec<Every>)| SetOf {
                    of,
                    first: first.clone(),
                    held: held.clone(),
                };
                let within = [Within {
                    numbers: numbers.clone(),
                    limits: limits.clone(),
                }];
                let sets = [set(&a), set(&b)];
                for steps in [steps, either] {
                    let got = count(&sets, &within, &steps, &order, card).unwrap();
                    let forth: Vec<u32> = (0..cells as u32).collect();
                    assert_eq!(count(&sets, &within, &steps, &forth, card).unwrap(), got);
                    // (some of them alone)
                    let some = count(&sets, &within, &steps, &[7, 2], card).unwrap();
                    assert_eq!((some[2], some[7]), (got[2], got[7]));
                    for (i, got) in got.iter().enumerate() {
                        let member = |m: &usize| {
                            let seen =
                                |s: &SetOf<'_>| s.groups(i).iter().any(|g| g.groups(0).any(|g| has(g, *m)));
                            let (x, y) = (seen(&sets[0]), seen(&sets[1]));
                            let own = numbers[*m];
                            let inside = limits[i].0 <= own && own <= limits[i].1;
                            if steps == either {
                                x && y || inside
                            } else {
                                x && !y && inside
                            }
                        };
                        assert_eq!(
                            *got,
                            (0..card).filter(member).count() as u64,
                            "cell {i} of {steps:?}"
                        );
                    }
                }
            }
        }
    }

    /// The few members of each cell, taken from their lists, are those that all the words of bits give.
    #[test]
    fn few_members_a_cell_are_judged_one_by_one() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let (card, groups) = (STRETCH.get() * 64 * 3 + 41, 400usize);
        let mut bits = Distinct::new(groups, card, usize::MAX).unwrap();
        let words = bits.words();
        let mut lists = SparseDistinct {
            card,
            offsets: vec![0],
            codes: Vec::new(),
            ids: false,
        };
        for g in 0..groups {
            let mut own: Vec<u32> = (0..drawn(&mut seed) % 200)
                .map(|_| (drawn(&mut seed) % 9_000 * 11 % card as u64) as u32)
                .collect();
            own.sort_unstable();
            own.dedup();
            for m in &own {
                bits.bits[g * words + *m as usize / 64] |= 1 << (m % 64);
            }
            lists.codes.extend(own);
            lists.offsets.push(lists.codes.len());
        }
        // (its own group, or none, and those before it or after it)
        let own = |i: usize| (i % 7 != 3).then_some((i as u32, 1));
        let before = |i: usize| Some((0, i as u32));
        let after = |i: usize| Some((i as u32 + 1, (groups - i - 1) as u32));
        let held = |of: &dyn Fn(usize) -> Option<(u32, u32)>| {
            let (mut first, mut held) = (vec![0u32], Vec::new());
            for i in 0..groups {
                held.extend(of(i).map(|(first, count)| Every {
                    first,
                    step: 1,
                    count,
                }));
                first.push(held.len() as u32);
            }
            (first, held)
        };
        let runs = [held(&own), held(&before), held(&after)];
        let within = [Within {
            numbers: (0..card)
                .map(|_| match drawn(&mut seed) % 30 {
                    0 => f64::NAN,
                    x => x as f64,
                })
                .collect(),
            limits: (0..groups)
                .map(|i| (f64::from(i as u32 % 5), f64::from(i as u32 % 31)))
                .collect(),
        }];
        let sets = |of| runs.clone().map(move |(first, held)| SetOf { of, first, held });
        let order: Vec<u32> = (0..groups as u32).collect();
        let kept = [Step::Set(0), Step::Set(1), Step::Both];
        let new = [
            Step::Set(0),
            Step::Set(1),
            Step::Without,
            Step::Within(0),
            Step::Both,
        ];
        let last = [
            Step::Set(0),
            Step::Within(0),
            Step::Without,
            Step::Set(2),
            Step::Without,
        ];
        let (of_lists, of_bits) = (sets(Groups::Lists(&lists)), sets(Groups::Bits(&bits)));
        for steps in [&kept[..], &new, &last] {
            let few = Few::of(&of_lists, &within, steps, &order).unwrap();
            assert!(
                few.words(&of_lists, &order, words) < words_of_all(&of_lists, &within, steps, &order, card)
            );
            assert!(Few::of(&of_bits, &within, steps, &order).is_none());
            let got = count(&of_lists, &within, steps, &order, card).unwrap();
            assert!(got.iter().any(|n| *n > 0));
            assert_eq!(
                got,
                count(&of_bits, &within, steps, &order, card).unwrap(),
                "{steps:?}"
            );
        }
        // (a cell of several groups, and a set beside: all the words)
        let several = [Step::Set(1), Step::Set(0), Step::Without];
        let either = [Step::Set(0), Step::Set(1), Step::Either];
        for steps in [several, either] {
            assert!(Few::of(&of_lists, &within, &steps, &order).is_none());
        }
    }

    #[test]
    fn steps_that_make_no_set_are_refused() {
        let none: [SetOf<'_>; 0] = [];
        assert!(count(&none, &[], &[], &[0], 10).is_none());
        assert!(count(&none, &[], &[Step::Both], &[0], 10).is_none());
        assert!(count(&none, &[], &[Step::Set(0)], &[0], 10).is_none());
    }
}
