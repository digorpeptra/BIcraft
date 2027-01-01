//! The rows of a grouping shared among the threads (`docs/dev/engine.md`, "Operators"): while the
//! cells are few beside the rows, each thread has all the cells for some of the rows, and what it finds is put together at the
//! end; when they are many, the rows are dealt out first by the cell they are in, and each thread has some of the cells for itself.
//!
//! Role: group table row (fast-path)

use bicraft_env::seams::Seam;

use super::*;
use crate::preview::seam;

/// Shares of the cells, each for one thread at a time.
const SHARES: usize = 16;

/// Rows from which they are dealt out: fewer are added up on one thread sooner.
const DEALT: Seam = seam("batch::dealt::DEALT", 1 << 17, 64);

#[cfg(test)]
thread_local! {
    /// Groupings whose rows were dealt out by their cells.
    pub(in super::super) static DEALT_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rows a thread looks at.
pub(super) enum Own<'r> {
    Between(usize, usize),
    /// Those in its cells, in order.
    Listed(Vec<&'r [u32]>),
}

impl Own<'_> {
    #[inline(always)]
    pub(super) fn each(&self, mut take: impl FnMut(usize)) {
        match self {
            Own::Between(from, to) => (*from..*to).looking().for_each(take),
            Own::Listed(lists) => lists
                .iter()
                .for_each(|rows| rows.iter().looking().for_each(|row| take(*row as usize))),
        }
    }
}

/// What the cells hold, some of them in each part.
pub(super) struct Cells<R> {
    parts: Vec<R>,
    /// The cells of a part.
    each: usize,
}

impl<R> Cells<R> {
    /// The part that has the cell `i`, and its place there.
    #[inline]
    pub(super) fn of(&self, i: usize) -> Option<(&R, usize)> {
        let part = self.parts.get(i.checked_div(self.each)?)?;
        Some((part, i.checked_rem(self.each)?))
    }

    pub(super) fn parts(&self) -> &[R] {
        &self.parts
    }
}

impl<T> Cells<Vec<T>> {
    pub(super) fn joined(self) -> Vec<T> {
        match <[Vec<T>; 1]>::try_from(self.parts) {
            Ok([all]) => all,
            Err(parts) => parts.into_iter().flatten().collect(),
        }
    }
}

/// The ranges of rows that tasks take, each with all the `count` cells: a few while they are few beside the `n` rows, else one.
fn tasks(n: usize, count: usize) -> usize {
    let most = n.checked_div(count.saturating_mul(4)).unwrap_or(SHARES);
    n.div_ceil(TASK.get()).min(most).clamp(1, SHARES)
}

/// Whether `n` rows in `count` cells are dealt out.
fn deals(n: usize, count: usize) -> bool {
    n >= DEALT.get() && tasks(n, count) < 4.min(n.div_ceil(TASK.get())) && u32::try_from(n).is_ok()
}

/// Bytes that dealing out takes meanwhile: the number of each row, and the slack of the lists.
pub(super) fn dealt_bytes(n: usize, count: usize) -> usize {
    if deals(n, count) { n.saturating_mul(6) } else { 0 }
}

/// `made` of the `n` rows, by the cell `at` says each is in: given the rows, the first of the cells they are in and how many these
/// are. Two that share the cells are put together by `merged`. `None`: a thread did not end.
pub(super) fn by_cells<R: Send>(
    (n, count): (usize, usize),
    at: &(dyn Fn(usize) -> usize + Sync),
    made: impl Fn(&Own<'_>, usize, usize) -> R + Sync,
    mut merged: impl FnMut(&mut R, R),
) -> Option<Cells<R>> {
    if !deals(n, count) {
        let tasks = tasks(n, count);
        let each = n.div_ceil(tasks).max(1);
        let parts = pool::map(tasks, |t| {
            let from = t.saturating_mul(each).min(n);
            made(&Own::Between(from, from.saturating_add(each).min(n)), 0, count)
        })?;
        let mut parts = parts.into_iter();
        let mut all = parts.next()?;
        parts.for_each(|part| merged(&mut all, part));
        return Some(Cells {
            parts: vec![all],
            each: count.max(1),
        });
    }
    #[cfg(test)]
    DEALT_OUT.with(|k| k.set(k.get().saturating_add(1)));
    let each = count.div_ceil(SHARES).max(1);
    let rows = n.div_ceil(SHARES).max(1);
    let dealt = pool::map(SHARES, |t| {
        let from = t.saturating_mul(rows).min(n);
        let to = from.saturating_add(rows).min(n);
        let room = to.saturating_sub(from) / SHARES;
        let mut lists: Vec<Vec<u32>> = (0..SHARES)
            .map(|_| Vec::with_capacity(room.saturating_add(room / 8)))
            .collect();
        for i in (from..to).looking() {
            // (one of a cell past the last is in none)
            if let Some(list) = at(i).checked_div(each).and_then(|share| lists.get_mut(share)) {
                list.push(row_number(i));
            }
        }
        lists
    })?;
    let parts = pool::map(SHARES, |share| {
        let first = share.saturating_mul(each).min(count);
        let own = dealt
            .iter()
            .filter_map(|lists| lists.get(share))
            .map(Vec::as_slice);
        made(
            &Own::Listed(own.collect()),
            first,
            each.min(count.saturating_sub(first)),
        )
    })?;
    Some(Cells { parts, each })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows are in the cells they say, however many these are beside the rows: each once, in their order within a thread's share.
    #[test]
    fn rows_dealt_out_are_in_their_cells() {
        let before = DEALT_OUT.with(std::cell::Cell::get);
        let n = 1usize << 17;
        let mut dealt = 0;
        for count in [1, 7, 1_000, n / 9, n / 4 + 3, n - 1, n, n + 5] {
            // (some cells have no row, and some rows no cell)
            let at = |i: usize| match i.wrapping_mul(7_919) % (count + 1) {
                cell if cell == count => usize::MAX,
                cell => cell,
            };
            let mut want = vec![(0u32, 0usize); count];
            for i in 0..n {
                if let Some((k, sum)) = want.get_mut(at(i)) {
                    (*k, *sum) = (*k + 1, *sum + i);
                }
            }
            let part = |rows: &Own<'_>, first: usize, len: usize| {
                let mut all = vec![(0u32, 0usize); len];
                rows.each(|i| {
                    if let Some((k, sum)) = all.get_mut(at(i).wrapping_sub(first)) {
                        (*k, *sum) = (*k + 1, *sum + i);
                    }
                });
                all
            };
            let cells = by_cells((n, count), &at, part, |all, part| {
                for (a, b) in all.iter_mut().zip(part) {
                    *a = (a.0 + b.0, a.1 + b.1);
                }
            })
            .unwrap();
            for (i, want) in want.iter().enumerate() {
                let (part, at) = cells.of(i).unwrap();
                assert_eq!(part.get(at), Some(want), "cell {i} of {count}");
            }
            assert_eq!(cells.joined(), want, "{count}");
            dealt += usize::from(dealt_bytes(n, count) > 0);
        }
        assert_eq!(DEALT_OUT.with(std::cell::Cell::get) - before, dealt);
        assert!(dealt >= 4, "{dealt}");
    }
}
