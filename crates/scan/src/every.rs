//! Every group of several columns together with what its rows add up to, made or folded while the groups are told apart
//! (`docs/dev/column-store.md`, "Groups told apart by their hash").
//!
//! The rows are dealt once to parts whose groups a core's own cache holds, as for the first groups (`firsts.rs`). A part is
//! added up as its groups are met; what is asked of a group is then said at once, so a fold over the groups (the largest sum, how
//! many are over a limit) writes no list of them. Where the groups themselves are asked for, those of a part follow one another as their
//! first rows do: the groups whose first rows are in one morsel are then put in the order of these rows, a morsel's in a
//! core's own cache. Nothing is sorted, no row is given a number, and no group is looked for again.
//!
//! Role: group row (fast-path)

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::combined::{Decoder, Reader, pool_or_one};
use crate::exact::CellSums;
use crate::firsts::{Dealt, EXACT_ROWS, Room, deal};
use crate::{Added, KeyPart, MORSEL, Selection, Sum, pool};

/// How the numbers a group's rows bring make one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Together {
    Sum,
    Least,
    Most,
}

/// A group, all of whose rows were met.
pub struct Group<'g> {
    /// How many rows it has.
    pub rows: u32,
    /// What each column of numbers makes of them.
    pub sums: &'g [Sum],
    told: &'g Decoder<'g>,
    key: u64,
}

impl Group<'_> {
    /// The code it has of column `c`.
    pub fn code(&self, c: usize) -> u32 {
        self.told.code(c, self.key)
    }
}

/// What a column of numbers makes of groups met one after the other: how many of the rows of each bring one, and the number.
#[derive(Clone, Copy)]
pub enum Made<'g> {
    Whole(&'g [u32], &'g [i64]),
    Real(&'g [u32], &'g [f64]),
}

/// Groups met one after the other, all of whose rows were met.
pub struct Groups<'g> {
    /// How many rows each has.
    pub rows: &'g [u32],
    /// What each column of numbers makes of them.
    pub made: Vec<Made<'g>>,
}

/// What was done of many groups at once.
pub enum Ahead {
    /// Nothing: each is to be asked by itself.
    Not,
    /// They are folded but for these, ascending, each to be asked by itself.
    Folded(Vec<u32>),
    /// The words of each were added, one group's after another's; which are kept (`None`: all of them).
    Said(Option<Vec<bool>>),
}

/// The groups kept, in the order of their first rows, and what each task folded.
pub struct Every<S> {
    /// How many groups the rows make.
    pub met: usize,
    /// How many are kept.
    pub kept: usize,
    /// The codes of those kept, a column each.
    pub codes: Vec<Vec<u32>>,
    /// What was said of those kept, a column each.
    pub said: Vec<Vec<u64>>,
    pub folded: Vec<S>,
}

/// The bytes [`every`] holds at once for `kept` rows that bring `brought` numbers each, where `said` are said of a group of `columns`
/// columns; what it gives included, with a group for each row.
pub fn every_bytes(kept: usize, brought: usize, said: usize, columns: usize) -> usize {
    let words = |n: usize| n.saturating_mul(8);
    let dealt = words(brought).saturating_add(8 + 2);
    // (what is said of the groups, a task's then all of them)
    let told = match said {
        0 => 0,
        _ => words(said).saturating_add(8 + 4),
    };
    let given = match said {
        0 => 0,
        _ => words(said).saturating_add(columns.saturating_mul(4)),
    };
    let most = dealt.max(given).saturating_add(told);
    kept.saturating_mul(most).saturating_add(1 << 22)
}

/// The bits of a number of a group, added one by one.
#[derive(Default)]
struct Adding {
    counts: Vec<u32>,
    wholes: Vec<i64>,
    reals: Vec<f64>,
}

impl Adding {
    /// Makes one number of what the rows of each group bring; `of`: the group of each row.
    fn add(
        &mut self,
        (how, whole): (Together, bool),
        groups: usize,
        of: &[u32],
        (dealt, p): Part<'_>,
        c: usize,
    ) {
        self.counts.clear();
        self.counts.resize(groups, 0);
        // (the numbers of the part's rows in a morsel, with the groups of these rows)
        let mut at = 0usize;
        let each = dealt.iter().map(move |d| {
            let own = d.at(p);
            let from = at;
            at = at.saturating_add(own.len());
            let xs = d.brought.get(c).and_then(|b| b.get(own)).unwrap_or(&[]);
            (of.get(from..at).unwrap_or(&[]), xs)
        });
        if whole {
            let start = match how {
                Together::Sum => 0,
                Together::Least => i64::MAX,
                Together::Most => i64::MIN,
            };
            self.wholes.clear();
            self.wholes.resize(groups, start);
            for (of, xs) in each {
                for (g, x) in of.iter().zip(xs) {
                    let x = *x as i64;
                    if x == Added::NO_WHOLE {
                        continue;
                    }
                    if let (Some(n), Some(s)) =
                        (self.counts.get_mut(*g as usize), self.wholes.get_mut(*g as usize))
                    {
                        *n = n.wrapping_add(1);
                        *s = match how {
                            Together::Sum => s.wrapping_add(x),
                            Together::Least => x.min(*s),
                            Together::Most => x.max(*s),
                        };
                    }
                }
            }
            return;
        }
        let start = match how {
            Together::Sum => 0.0,
            Together::Least => f64::INFINITY,
            Together::Most => f64::NEG_INFINITY,
        };
        self.reals.clear();
        self.reals.resize(groups, start);
        let mut long = false;
        for (of, xs) in each.clone() {
            for (g, x) in of.iter().zip(xs) {
                if *x == Added::NO_REAL {
                    continue;
                }
                let x = f64::from_bits(*x);
                if let (Some(n), Some(s)) =
                    (self.counts.get_mut(*g as usize), self.reals.get_mut(*g as usize))
                {
                    *n = n.wrapping_add(1);
                    long |= *n > EXACT_ROWS;
                    *s = match how {
                        Together::Sum => *s + x,
                        Together::Least => x.min(*s),
                        Together::Most => x.max(*s),
                    };
                }
            }
        }
        // (one number is its sum, and a double added to another is what is nearest to theirs: longer groups are added
        // without an error)
        if !long || how != Together::Sum {
            return;
        }
        let is_long = |g: &u32| self.counts.get(*g as usize).is_some_and(|n| *n > EXACT_ROWS);
        let some = each
            .flat_map(|(of, xs)| of.iter().zip(xs))
            .filter(|(g, x)| **x != Added::NO_REAL && is_long(g));
        let (cells, xs): (Vec<u32>, Vec<f64>) = some.map(|(g, x)| (*g, f64::from_bits(*x))).unzip();
        let mut sums = CellSums::new(groups);
        sums.add(&cells, &xs);
        for (g, (x, n)) in self.reals.iter_mut().zip(&self.counts).enumerate() {
            if *n > EXACT_ROWS {
                *x = sums.sum(g).0.value();
            }
        }
    }

    fn made(&self, whole: bool) -> Made<'_> {
        match whole {
            true => Made::Whole(&self.counts, &self.wholes),
            false => Made::Real(&self.counts, &self.reals),
        }
    }

    #[inline(always)]
    fn sum(&self, g: usize, whole: bool) -> Sum {
        let n = self.counts.get(g).copied().unwrap_or(0);
        match whole {
            true => Sum::Whole(n, self.wholes.get(g).copied().unwrap_or(0)),
            false => Sum::Real(n, self.reals.get(g).copied().unwrap_or(0.0)),
        }
    }
}

/// What a task reads its parts in.
#[derive(Default)]
struct Desk {
    room: Room,
    /// The group of each row of the part.
    of: Vec<u32>,
    adding: Vec<Adding>,
}

/// The rows dealt, and which of their parts.
type Part<'d> = (&'d [Dealt], usize);

/// The groups that a task keeps: those of a part after those of the one before, in the order of their first rows.
#[derive(Default)]
struct Kept {
    keys: Vec<u64>,
    rows: Vec<u32>,
    /// What is said of each, together.
    said: Vec<u64>,
    /// Where the groups end whose first rows are in each morsel, a part's morsels after those of the one before.
    ends: Vec<usize>,
}

impl Kept {
    /// Keeps of the groups of `room`, whose words were just added, those that `keep` says.
    fn keep(&mut self, room: &Room, keep: &[bool], said: usize) {
        let start = self
            .said
            .len()
            .saturating_sub(room.keys.len().saturating_mul(said));
        let mut to = start;
        for (g, ((key, row), _)) in (room.keys.iter().zip(&room.rows).zip(keep))
            .enumerate()
            .filter(|(_, (_, k))| **k)
        {
            self.keys.push(*key);
            self.rows.push(*row);
            let from = start.saturating_add(g.saturating_mul(said));
            self.said.copy_within(from..from.saturating_add(said), to);
            to = to.saturating_add(said);
        }
        self.said.truncate(to);
    }

    /// Ends a part: its groups are cut where the morsels of `rows` rows do.
    fn close(&mut self, morsels: usize) {
        let mut at = self.ends.last().copied().unwrap_or(0);
        for m in 1..=morsels {
            let end = m.saturating_mul(MORSEL.get());
            let own = self.rows.get(at..).unwrap_or(&[]);
            at = at.saturating_add(own.iter().take_while(|r| (**r as usize) < end).count());
            self.ends.push(at);
        }
    }

    /// The places of those whose first rows are in morsel `m` of `morsels`, a stretch for each part.
    fn within(&self, m: usize, morsels: usize) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        let ends = (m..self.ends.len()).step_by(morsels.max(1));
        ends.map(|i| {
            let end = |i: usize| self.ends.get(i).copied().unwrap_or(0);
            i.checked_sub(1).map_or(0, end)..end(i)
        })
    }
}

/// What a morsel's groups fill: the codes of each column, and each number said.
type Share<'d> = (Vec<&'d mut [u32]>, Vec<&'d mut [u64]>);

/// Cuts `of` in pieces that end at `ends`.
fn cut<'d, T>(mut of: &'d mut [T], ends: &[usize]) -> Vec<&'d mut [T]> {
    let mut before = 0usize;
    let mut out = Vec::with_capacity(ends.len());
    for end in ends {
        let len = end.saturating_sub(before).min(of.len());
        let (own, rest) = std::mem::take(&mut of).split_at_mut(len);
        out.push(own);
        (of, before) = (rest, *end);
    }
    out
}

/// The groups that the rows of `sel` make by `parts`. `brings`: the numbers each row brings, and how those of a group make one.
/// `tell` is asked once of each group, whichever thread met it and in no order: it folds the group into what `make` gave the task, writes
/// the `said` words asked of it, and says whether the group is kept; `None` of it: the groups are answered another way. `ahead` is asked
/// before it of many groups at once ([`Ahead`]). `None`: the columns make more combinations than 64 bits
/// count, a sum may pass 64 bits, `tell` gave none, or a worker failed.
pub fn every<S: Send>(
    sel: &Selection<'_>,
    parts: &[KeyPart<'_>],
    brings: &[(&Added<'_>, Together)],
    said: usize,
    make: impl Fn() -> S + Sync,
    ahead: impl Fn(&mut S, &Groups<'_>, &mut Vec<u64>) -> Ahead + Sync,
    tell: impl Fn(&mut S, &Group<'_>, &mut [u64]) -> Option<bool> + Sync,
) -> Option<Every<S>> {
    if !brings.iter().all(|(b, _)| b.read_by_blocks(sel.rows)) {
        return None;
    }
    let (read, told) = Reader::with_codes(sel, parts)?;
    let numbers: Vec<&Added<'_>> = brings.iter().map(|(b, _)| *b).collect();
    let (dealt, bits, rows) = deal(sel, &read, None, &numbers)?;
    let count = 1usize << bits;
    let morsels = sel.rows.div_ceil(MORSEL.get());
    let met = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let whole: Vec<bool> = brings.iter().map(|(b, _)| b.is_whole()).collect();
    // (a few tasks a thread: each keeps its room from a part to the next)
    let share = count
        .div_ceil(crate::pieces(crate::configured_threads()).min(count))
        .max(1);
    let one = |t: usize| -> Option<(S, Kept)> {
        let own = (t.saturating_mul(share)..count).take(share);
        let mut state = make();
        let mut desk = Desk::default();
        desk.adding.resize_with(brings.len(), Adding::default);
        let mut sums = vec![Sum::Rows(0); brings.len()];
        let mut out = vec![0u64; said];
        let mut kept = Kept::default();
        if said > 0 {
            // (as if each row were a group: what is not written takes no memory)
            let most = rows.div_ceil(count.div_ceil(share)).saturating_mul(9) / 8;
            kept.keys.reserve(most);
            kept.rows.reserve(most);
            kept.said.reserve(most.saturating_mul(said));
        }
        let mut groups = 0usize;
        for p in own {
            if failed.load(Ordering::Relaxed) {
                return None;
            }
            let part = (dealt.as_slice(), p);
            desk.told_apart(part, bits);
            let held = desk.room.keys.len();
            for (c, ((adding, whole), (_, how))) in desk.adding.iter_mut().zip(&whole).zip(brings).enumerate()
            {
                adding.add((*how, *whole), held, &desk.of, part, c);
            }
            groups = groups.saturating_add(held);
            let all = Groups {
                rows: &desk.room.counts,
                made: desk.adding.iter().zip(&whole).map(|(a, w)| a.made(*w)).collect(),
            };
            // (those that are left to be asked one by one)
            let left: Option<Vec<u32>> = match ahead(&mut state, &all, &mut kept.said) {
                Ahead::Not => None,
                Ahead::Folded(left) => Some(left),
                Ahead::Said(None) => {
                    kept.keys.extend_from_slice(&desk.room.keys);
                    kept.rows.extend_from_slice(&desk.room.rows);
                    Some(Vec::new())
                }
                Ahead::Said(Some(keep)) => {
                    kept.keep(&desk.room, &keep, said);
                    Some(Vec::new())
                }
            };
            let each = left.as_ref().map_or(held, Vec::len);
            for i in 0..each {
                let g = left.as_ref().map_or(Some(i), |l| l.get(i).map(|g| *g as usize));
                let Some(g) = g else { continue };
                let (Some(key), Some(n), Some(row)) = (
                    desk.room.keys.get(g),
                    desk.room.counts.get(g),
                    desk.room.rows.get(g),
                ) else {
                    continue;
                };
                for ((slot, adding), whole) in sums.iter_mut().zip(&desk.adding).zip(&whole) {
                    *slot = adding.sum(g, *whole);
                }
                let group = Group {
                    rows: *n,
                    sums: &sums,
                    told: &told,
                    key: *key,
                };
                let Some(keep) = tell(&mut state, &group, &mut out) else {
                    failed.store(true, Ordering::Relaxed);
                    return None;
                };
                if keep && said > 0 {
                    kept.keys.push(*key);
                    kept.rows.push(*row);
                    kept.said.extend_from_slice(&out);
                }
            }
            if said > 0 {
                kept.close(morsels);
            }
        }
        met.fetch_add(groups, Ordering::Relaxed);
        Some((state, kept))
    };
    let made: Option<Vec<(S, Kept)>> = pool_or_one(rows, count.div_ceil(share), one)?
        .into_iter()
        .collect();
    drop(dealt);
    let (folded, kept): (Vec<S>, Vec<Kept>) = made?.into_iter().unzip();
    let mut made = Every {
        met: met.into_inner(),
        kept: kept.iter().map(|k| k.keys.len()).sum(),
        codes: vec![Vec::new(); parts.len()],
        said: vec![Vec::new(); said],
        folded,
    };
    if said == 0 {
        return Some(made);
    }
    // the groups by the morsel of their first rows
    let held = pool_or_one(made.kept, morsels, |m| {
        let each = kept.iter().flat_map(|k| k.within(m, morsels));
        each.map(|at| at.len()).sum::<usize>()
    })?;
    let ends: Vec<usize> = held
        .iter()
        .scan(0usize, |n, own| {
            *n = n.saturating_add(*own);
            Some(*n)
        })
        .collect();
    made.codes
        .iter_mut()
        .for_each(|c| *c = pool::filled(made.kept, |_, _: &mut [u32]| ()));
    made.said
        .iter_mut()
        .for_each(|c| *c = pool::filled(made.kept, |_, _: &mut [u64]| ()));
    let mut into: Vec<Share<'_>> = Vec::new();
    into.resize_with(morsels, Default::default);
    for c in &mut made.codes {
        into.iter_mut().zip(cut(c, &ends)).for_each(|(i, c)| i.0.push(c));
    }
    for c in &mut made.said {
        into.iter_mut().zip(cut(c, &ends)).for_each(|(i, c)| i.1.push(c));
    }
    let gather = |m: usize, (mut codes, mut out): Share<'_>| {
        // (a place is how many first rows of the morsel are before)
        let from = m.saturating_mul(MORSEL.get());
        let mut marks = vec![(0u64, 0u32); MORSEL.get().div_ceil(64)];
        let place = |row: u32| (row as usize).wrapping_sub(from);
        for k in &kept {
            for at in k.within(m, morsels) {
                for row in k.rows.get(at).unwrap_or(&[]) {
                    if let Some((w, _)) = marks.get_mut(place(*row) / 64) {
                        *w |= 1 << (place(*row) % 64);
                    }
                }
            }
        }
        let mut n = 0u32;
        for (w, before) in &mut marks {
            *before = n;
            n = n.wrapping_add(w.count_ones());
        }
        // (a column after the other: the codes of ids far apart are looked up side by side)
        let mut to: Vec<u32> = Vec::new();
        for k in &kept {
            for at in k.within(m, morsels) {
                to.clear();
                to.extend(k.rows.get(at.clone()).unwrap_or(&[]).iter().map(|row| {
                    let (w, before) = marks.get(place(*row) / 64).copied().unwrap_or((0, 0));
                    let bit = 1u64 << (place(*row) % 64);
                    before.wrapping_add((w & (bit - 1)).count_ones())
                }));
                let keys = k.keys.get(at.clone()).unwrap_or(&[]);
                for (c, codes) in codes.iter_mut().enumerate() {
                    told.codes(c, keys, &to, codes);
                }
                let words = at.start.saturating_mul(said)..at.end.saturating_mul(said);
                let words = k.said.get(words).unwrap_or(&[]);
                for (o, out) in out.iter_mut().enumerate() {
                    for (to, x) in to.iter().zip(words.iter().skip(o).step_by(said)) {
                        if let Some(slot) = out.get_mut(*to as usize) {
                            *slot = *x;
                        }
                    }
                }
            }
        }
    };
    if crate::too_small(made.kept) || crate::configured_threads() <= 1 {
        for (m, into) in into.into_iter().enumerate() {
            pool::look();
            gather(m, into);
        }
    } else if !pool::each(into, gather) {
        return None;
    }
    Some(made)
}

impl Desk {
    /// Numbers the groups of a part's rows as they are met.
    fn told_apart(&mut self, (dealt, p): Part<'_>, bits: u32) {
        let rows: usize = dealt.iter().map(|d| d.at(p).len()).sum();
        let mask = self.room.empty_for(rows);
        self.of.clear();
        self.of.reserve(rows);
        for (m, d) in dealt.iter().enumerate() {
            let at = d.at(p);
            let from = m.wrapping_mul(MORSEL.get()) as u32;
            let keys = d.keys.get(at.clone()).unwrap_or(&[]);
            for (k, r) in keys.iter().zip(d.rows.get(at).unwrap_or(&[])) {
                let g = self
                    .room
                    .group(*k, from.wrapping_add(u32::from(*r)), (bits, mask));
                self.room.count(g);
                self.of.push(g as u32);
            }
        }
    }
}

#[cfg(test)]
#[path = "every_tests.rs"]
pub(crate) mod tests;
