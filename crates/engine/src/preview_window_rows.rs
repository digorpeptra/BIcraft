//! A window anywhere in a table visual of columns alone whose rows are more than are kept whole
//! (`crate::visual_rows::whole_rows`): rows 7,000,001 to 7,000,200 without those before them, G850.
//!
//! The visual lists each combination of its columns once, so a window is not found by counting rows of the table. The keys of
//! the rows, whose order is the visual's ([`rank_keys`]), are cut in parts by those of some rows taken all over the table; how
//! many different keys each part has is counted once ([`Marks`], kept for the next windows). A window is then in one part or a few: one pass
//! over the rows keeps their keys alone, which are put in order.
//!
//! Role: select visual row (fast-path)

use bicraft_scan::pool;

use super::{
    Eval, Fail, GROUP_BLOCK, Out, Ranked, Reach, each_once, limit, rank_keys, ranked_values, unsupported,
};

/// Rows of the table in each part, about, and most parts.
const ROWS_A_PART: usize = limit(1 << 14, 8);
const MOST_PARTS: usize = 1 << 10;
/// Rows whose keys tell where to cut, for each part.
const SAMPLED: usize = 16;
/// Rows whose keys are held at once while the parts are counted.
const AT_ONCE: usize = limit(1 << 22, 64);
/// Rows read by one task.
const TASK: usize = limit(1 << 17, 32);

#[cfg(test)]
thread_local! {
    /// How many times the parts of a visual were counted on this thread.
    pub(in crate::preview) static COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where the parts of a visual's rows begin.
pub(super) struct Marks {
    /// What the rows depend on (`State::window_of`).
    of: u64,
    /// The first key of each part but the first.
    bounds: Vec<u128>,
    /// The rows of the visual before each part, then all of them.
    before: Vec<usize>,
}

/// The rows of a table as keys in the visual's order.
struct Keyed<'e> {
    rows: usize,
    reaches: &'e [Reach],
    ranked: &'e [Ranked],
    mask: Option<&'e [bool]>,
}

impl Keyed<'_> {
    /// Gives `each` the key of every row from `from` up to `to` that the filters leave.
    fn each(&self, from: usize, to: usize, mut each: impl FnMut(u128)) {
        let block = GROUP_BLOCK.min(to.saturating_sub(from));
        let (mut keys, mut codes) = (vec![0u128; block], vec![0u32; block]);
        let mut buf = Vec::new();
        let mut start = from;
        while start < to {
            let len = block.min(to.saturating_sub(start));
            let (Some(k), Some(c)) = (keys.get_mut(..len), codes.get_mut(..len)) else {
                return;
            };
            rank_keys(self.reaches, self.ranked, start, k, c, &mut buf);
            for (i, key) in k.iter().enumerate() {
                let at = start.saturating_add(i);
                if self.mask.is_none_or(|m| m.get(at) == Some(&true)) {
                    each(*key);
                }
            }
            start = start.saturating_add(len);
        }
    }

    /// What `make` makes of the rows, a stretch of them for each task.
    fn tasks<R: Send>(&self, make: impl Fn(usize, usize) -> R + Sync) -> Vec<R> {
        let tasks = self.rows.div_ceil(TASK);
        let one = |t: usize| {
            let from = t.saturating_mul(TASK);
            make(from, from.saturating_add(TASK).min(self.rows))
        };
        pool::map(tasks, one).unwrap_or_else(|| (0..tasks).map(one).collect())
    }

    /// The first keys of the parts to cut the rows in.
    fn bounds(&self) -> Vec<u128> {
        let parts = self.rows.div_ceil(ROWS_A_PART).clamp(1, MOST_PARTS);
        let step = self.rows.div_ceil(parts.saturating_mul(SAMPLED)).max(1);
        let mut some = Vec::with_capacity(parts.saturating_mul(SAMPLED));
        for at in (0..self.rows).step_by(step) {
            self.each(at, at.saturating_add(1).min(self.rows), |k| some.push(k));
        }
        some.sort_unstable();
        let every = some.len().div_ceil(parts).max(1);
        let mut bounds: Vec<u128> = some.into_iter().step_by(every).skip(1).collect();
        bounds.dedup();
        bounds
    }

    /// The different keys, in order, of each of the parts `first` up to `last`, not included.
    fn of_parts(&self, bounds: &[u128], (first, last): (usize, usize)) -> Vec<Vec<u128>> {
        let count = last.saturating_sub(first);
        let made = self.tasks(|from, to| {
            let mut own: Vec<Vec<u128>> = vec![Vec::new(); count];
            self.each(from, to, |k| {
                let part = bounds.partition_point(|b| *b <= k);
                if let Some(own) = part.checked_sub(first).and_then(|p| own.get_mut(p)) {
                    own.push(k);
                }
            });
            own
        });
        let one = |p: usize| {
            let mut all: Vec<u128> = Vec::new();
            for own in &made {
                all.extend_from_slice(own.get(p).map_or(&[], Vec::as_slice));
            }
            all.sort_unstable();
            all.dedup();
            all
        };
        pool::map(count, one).unwrap_or_else(|| (0..count).map(one).collect())
    }
}

/// The rows of a window, how many are before them, and how many there are in all.
pub(super) type Window = (Vec<Vec<Out>>, usize, usize);

impl Eval<'_, '_> {
    /// The `take` rows after the first `skip` of a visual of the grouping columns alone, whose rows are those of `table`, in the order `spec`.
    /// `None` when that order is not one of the values alone ([`Eval::top_rows`]).
    pub(super) fn window_rows(
        &mut self,
        table: &str,
        spec: &[(usize, bool)],
        (skip, take): (usize, usize),
    ) -> Result<Option<Window>, Fail> {
        let order = each_once(spec);
        if order.len() != self.groups.len() {
            return Ok(None);
        }
        let Some(ranked) = self.ranked(&order)? else {
            return Ok(None);
        };
        let rows = self.ctx.rows(table)?;
        let mut reaches = Vec::with_capacity(order.len());
        for (g, _) in &order {
            reaches.push(self.reach(table, *g, rows)?);
        }
        let mask = self.masks.get(&table.to_lowercase()).cloned().flatten();
        let keyed = Keyed {
            rows,
            reaches: &reaches,
            ranked: &ranked,
            mask: mask.as_deref().map(Vec::as_slice),
        };
        let bytes = AT_ONCE.min(rows).saturating_mul(2 * size_of::<u128>());
        let _held = self.reserve(table, "find a window of its rows", bytes)?;
        let of = self.ctx.st.window_of;
        let kept = self.ctx.st.marks.take();
        let marks = match kept.filter(|m| of == Some(m.of)) {
            Some(m) => m,
            None => {
                #[cfg(test)]
                COUNTED.with(|n| n.set(n.get().saturating_add(1)));
                let bounds = keyed.bounds();
                let part_of = |k: u128| bounds.partition_point(|b| *b <= k);
                let parts = bounds.len().saturating_add(1);
                let counted = keyed.tasks(|from, to| {
                    let mut own = vec![0usize; parts];
                    keyed.each(from, to, |k| {
                        if let Some(n) = own.get_mut(part_of(k)) {
                            *n = n.saturating_add(1);
                        }
                    });
                    own
                });
                let of_part = |p: usize| counted.iter().filter_map(|c| c.get(p)).sum::<usize>();
                let mut before = vec![0usize];
                let mut all = 0usize;
                let mut first = 0usize;
                while first < parts {
                    if self.ctx.s.is_cancelled() {
                        return unsupported(crate::CANCELLED);
                    }
                    // (as many parts as may be held together, one at least)
                    let (mut last, mut held) = (first, 0usize);
                    while last < parts && (last == first || held.saturating_add(of_part(last)) <= AT_ONCE) {
                        held = held.saturating_add(of_part(last));
                        last = last.saturating_add(1);
                    }
                    for keys in keyed.of_parts(&bounds, (first, last)) {
                        all = all.saturating_add(keys.len());
                        before.push(all);
                    }
                    first = last;
                }
                Marks {
                    of: of.unwrap_or(0),
                    bounds,
                    before,
                }
            }
        };
        let all = marks.before.last().copied().unwrap_or(0);
        let skip = skip.min(all);
        let until = skip.saturating_add(take).min(all);
        // the parts that have the window
        let first = marks.before.partition_point(|b| *b <= skip).saturating_sub(1);
        let last = marks.before.partition_point(|b| *b < until);
        let from = marks.before.get(first).copied().unwrap_or(0);
        let keys: Vec<u128> = match until > skip {
            true => keyed.of_parts(&marks.bounds, (first, last)).concat(),
            false => Vec::new(),
        };
        let width = self.groups.len();
        let own = keys
            .into_iter()
            .skip(skip.saturating_sub(from))
            .take(until.saturating_sub(skip));
        let made = own.map(|k| ranked_values(k, &order, &ranked, width)).collect();
        if of.is_some() {
            self.ctx.st.marks = Some(marks);
        }
        Ok(Some((made, skip, all)))
    }
}
