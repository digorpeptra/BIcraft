//! The distinct data ids of a column in the order its rows meet them, with the table that numbers them, when they
//! are many and spread over a range no cache holds a bit for each of: amounts in cents, sizes in bytes, telephone
//! numbers.
//!
//! A set of the ids met ([`crate::IdSet`]) waits for the memory at each row then, on every thread, and the threads'
//! sets are joined by looking each id up in those before; the table is made after, by dealing the ids once more. Here
//! the rows are dealt once, by the value of their id, into ranges that a thread sorts in its own cache. Each range gives its
//! ids in ascending order, as the table wants them, and the first row of each; an id's number is how many of these
//! rows are up to its own.
//!
//! Role: index column (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::packed::{SegData, Segment};
use crate::pool::Once as _;
use crate::{IdTable, pool};

/// Rows a thread deals at once, and rows of a range, about.
const SHARE: Seam = Seam::new("scan::firstmet::SHARE", if cfg!(test) { 1 << 8 } else { 1 << 16 });
const RANGE: Seam = Seam::new("scan::firstmet::RANGE", if cfg!(test) { 1 << 5 } else { 1 << 14 });

/// Ranges at most.
const RANGES: usize = 256;

/// The largest id from which it is worth it: a set of those below has its bits in the nearest caches.
const SPREAD: Seam = Seam::new(
    "scan::firstmet::SPREAD",
    if cfg!(test) { 1 << 12 } else { 1 << 23 },
);

/// The largest id from which a column is numbered once a code is asked for ([`Numbering`]): what it takes to number fewer is
/// little beside what it takes to read them.
const PUT_OFF: Seam = Seam::new(
    "scan::firstmet::PUT_OFF",
    if cfg!(test) { 1 << 8 } else { 1 << 18 },
);

/// Bytes a row takes while it is dealt, about: with its id, then among the first rows.
const DEALT: usize = 20;

/// Ids unpacked at once.
const BLOCK: usize = 1 << 11;

/// Blocks looked at to tell whether the ids are many, and rows for each id under which they are.
const SAMPLED: Seam = Seam::new("scan::firstmet::SAMPLED", if cfg!(test) { 1 } else { 16 });
const REPEATED: Seam = Seam::new("scan::firstmet::REPEATED", 16);

/// See the module documentation.
#[derive(Debug)]
pub struct FirstMet {
    /// The distinct ids, in the order the rows first meet them.
    pub ids: Vec<u32>,
    /// The number of each from 1 on, in that order; 0 for the blank one.
    pub table: IdTable,
    /// The lowest and the highest id of each segment (the first above the second: it has no row).
    pub ranges: Vec<(u32, u32)>,
}

/// Some rows of a segment: those of a plain one from a place on, or every run of another.
struct Share<'s> {
    seg: usize,
    of: &'s Segment,
    from: usize,
    rows: usize,
    /// The row of the column its segment starts at.
    start: usize,
}

impl Share<'_> {
    /// `f(row, ids)` over its ids, a run giving the first of its rows alone.
    fn each(&self, mut f: impl FnMut(usize, &[u32])) {
        let mut buf = [0u32; BLOCK];
        let mut unpack = |ids: &crate::Ids, from: usize, rows: usize, start: usize| {
            for at in (0..rows).step_by(BLOCK) {
                pool::read(BLOCK);
                let n = BLOCK.min(rows - at);
                if let Some(b) = buf.get_mut(..n) {
                    ids.fill(from.saturating_add(at), b);
                    f(start.saturating_add(at), b);
                }
            }
        };
        match &self.of.data {
            SegData::Plain(ids) => unpack(ids, self.from, self.rows, self.start.saturating_add(self.from)),
            SegData::Rle { runs, sub } => {
                // (a run of no row meets no id)
                for r in runs.iter().filter(|r| r.len > 0) {
                    let start = self.start.saturating_add(r.start as usize);
                    match r.packed {
                        true => unpack(sub, r.id as usize, r.len as usize, start),
                        false => unpack(&crate::Ids::Seq { first: r.id }, 0, 1, start),
                    }
                }
            }
        }
    }
}

/// The rows of `segs` cut into shares.
fn shares(segs: &[Segment]) -> (Vec<Share<'_>>, usize) {
    let (mut out, mut start) = (Vec::new(), 0usize);
    for (seg, of) in segs.iter().enumerate() {
        let step = match of.data {
            SegData::Plain(_) => SHARE.get(),
            SegData::Rle { .. } => of.rows.max(1),
        };
        for from in (0..of.rows).step_by(step) {
            let rows = step.min(of.rows - from);
            out.push(Share {
                seg,
                of,
                from,
                rows,
                start,
            });
        }
        start = start.saturating_add(of.rows);
    }
    (out, start)
}

/// Some ids from all over the column, ascending, and how many different ones it has, about; `None` when the same come again so often that the column has few.
fn sample(shares: &[Share<'_>], rows: usize, least: usize) -> Option<(Vec<u32>, usize)> {
    let mut some = Vec::with_capacity(SAMPLED.get() * BLOCK);
    let step = shares.len().div_ceil(SAMPLED.get()).max(1);
    for s in shares.iter().step_by(step) {
        let full = some.len().saturating_add(BLOCK);
        s.each(|_, ids| {
            let room = full.saturating_sub(some.len());
            some.extend(ids.iter().take(room));
        });
    }
    some.sort_unstable();
    // (how many there are by how many came once and twice, whatever their shares: Chao, 1984)
    let (mut once, mut twice, mut distinct) = (0usize, 0usize, 0usize);
    for same in some.chunk_by(|a, b| a == b) {
        distinct = distinct.saturating_add(1);
        once = once.saturating_add(usize::from(same.len() == 1));
        twice = twice.saturating_add(usize::from(same.len() == 2));
    }
    let about = distinct.saturating_add(once.saturating_mul(once) / (2 * twice.max(1)));
    (about >= (rows / REPEATED.get()).max(least)).then(|| (some, about.min(rows)))
}

/// What is known of a column worth it before its ids are found.
struct Worth<'s> {
    shares: Vec<Share<'s>>,
    rows: usize,
    /// Some of its ids, ascending, and how many different ones there are, about.
    sample: Vec<u32>,
    about: usize,
    max: u32,
}

/// `segs` when they have at least `least` ids, about, spread over a wide range and seldom the same.
fn worth(segs: &[Segment], least: usize, spread: u32) -> Option<Worth<'_>> {
    let max = segs.iter().map(|s| s.max_id).max()?;
    let (shares, rows) = shares(segs);
    if rows < least || u32::try_from(rows).is_err() || max < spread {
        return None;
    }
    let (sample, about) = sample(&shares, rows, least)?;
    Some(Worth {
        shares,
        rows,
        sample,
        about,
        max,
    })
}

/// The distinct ids of `segs`, `blank` numbered 0. `None`: not such a column (fewer than `least` ids, about, among
/// others), or a worker failed.
pub fn first_met(segs: &[Segment], blank: u32, least: usize) -> Option<FirstMet> {
    found(worth(segs, least, SPREAD.get() as u32)?, segs.len(), blank, None)
}

/// [`first_met`] of the `segs` segments of a column worth it; `far`: whether the table numbers the ids held or has an
/// entry for every one, told by how many there are when it is not given.
fn found(of: Worth<'_>, segs: usize, blank: u32, far: Option<bool>) -> Option<FirstMet> {
    let Worth {
        shares,
        rows,
        sample,
        about,
        max,
    } = of;
    // (counted against the memory limit while it lasts, so that others make room for it; without room it goes on all the
    // same, for there is no column without it)
    let table = if far == Some(true) { about } else { max as usize };
    let bytes = rows.saturating_mul(DEALT).saturating_add(table.saturating_mul(4));
    let _passing = bicraft_mem::passing(bytes, !pool::is_inside());
    // each range starts at one of these, but for the first
    let ranges = (rows / RANGE.get()).clamp(1, RANGES);
    let step = sample.len().div_ceil(ranges).max(1);
    let mut cuts: Vec<u32> = sample.iter().skip(step).step_by(step).copied().collect();
    cuts.dedup();

    let dealt = pool::map(shares.len(), |i| shares.get(i).map(|s| deal(s, &cuts)))?;
    let dealt = dealt.into_iter().collect::<Option<Vec<Dealt>>>()?;
    let mut ends = vec![(u32::MAX, 0u32); segs];
    for (s, d) in shares.iter().zip(&dealt) {
        let of = ends.get_mut(s.seg)?;
        *of = (of.0.min(d.ends.0), of.1.max(d.ends.1));
    }
    // (the statistics said how far apart they may be)
    let max = ends.iter().filter(|(lo, hi)| lo <= hi).map(|e| e.1).max()?;

    // the ids of each range, ascending, and the first row of each
    let sorted: Vec<(Vec<u32>, Vec<u32>)> = pool::map(cuts.len().saturating_add(1), |r| {
        let of = || dealt.iter().filter_map(|d| d.of(r));
        let mut pairs: Vec<u64> = Vec::with_capacity(of().map(<[u64]>::len).sum());
        of().for_each(|p| pairs.extend_from_slice(p));
        pairs.sort_unstable();
        pairs.dedup_by_key(|p| *p >> 32);
        let first = pairs.iter().map(|p| *p as u32).collect();
        (pairs.iter().map(|p| (*p >> 32) as u32).collect(), first)
    })?;
    drop(dealt);
    let distinct: usize = sorted.iter().map(|s| s.0.len()).sum();
    let far = far.unwrap_or_else(|| IdTable::is_for_far(max, distinct));

    // a bit for each row that is the first of an id, and how many are before each word of them
    let bits: Vec<AtomicU64> = std::iter::repeat_with(AtomicU64::default)
        .take(rows.div_ceil(64))
        .collect();
    pool::map(sorted.len(), |r| {
        for row in sorted.get(r).map_or(&[][..], |s| &s.1) {
            if let Some(w) = bits.get(*row as usize / 64) {
                w.fetch_or(1 << (row % 64), Ordering::Relaxed);
            }
        }
    })?;
    let mut before = Vec::with_capacity(bits.len());
    let mut n = 0u32;
    for w in &bits {
        before.push(n);
        n = n.saturating_add(w.load(Ordering::Relaxed).count_ones());
    }
    let place = |row: u32| {
        let w = row as usize / 64;
        let lower = bits.get(w).map_or(0, |b| b.load(Ordering::Relaxed)) & ((1 << (row % 64)) - 1);
        before
            .get(w)
            .copied()
            .unwrap_or(0)
            .saturating_add(lower.count_ones())
    };
    let codes = pool::map(sorted.len(), |r| {
        let (own, first) = sorted.get(r)?;
        let number = |(id, row): (&u32, &u32)| match *id == blank {
            true => 0,
            false => place(*row).saturating_add(1),
        };
        Some(own.iter().zip(first).map(number).collect::<Vec<u32>>())
    })?;
    let mut codes = codes.into_iter().collect::<Option<Vec<_>>>()?;
    let ascending: Vec<Vec<u32>> = sorted.into_iter().map(|s| s.0).collect();
    let table = match far {
        true => {
            codes.insert(0, vec![0]);
            IdTable::of_ascending(pool::joined(ascending), pool::joined(codes))
        }
        false => IdTable::of_every((&pool::joined(ascending), &pool::joined(codes)), max),
    };
    // the ids of the rows that have a bit, one share after the other
    let met = pool::map(shares.len(), |i| {
        let mut met = Vec::new();
        shares.get(i)?.each(|from, ids| {
            for (at, some) in (from..).step_by(64).zip(ids.chunks(64)) {
                let mut first = rows_from(&bits, at);
                if first == u64::MAX && some.len() == 64 {
                    met.extend_from_slice(some);
                    continue;
                }
                if let Some(left) = 64usize.checked_sub(some.len()).filter(|l| *l > 0) {
                    first &= u64::MAX >> left;
                }
                while first != 0 {
                    met.extend(some.get(first.trailing_zeros() as usize));
                    first &= first - 1;
                }
            }
        });
        Some(met)
    })?;
    Some(FirstMet {
        ids: pool::joined(met.into_iter().collect::<Option<Vec<_>>>()?),
        table,
        ranges: ends,
    })
}

/// The numbers of a column's ids, found when a code is first asked for: a sum reads the ids of the rows, and an order
/// by numbers whose ids rise with them does too.
#[derive(Debug)]
pub struct Numbering {
    segs: Arc<Vec<Segment>>,
    rows: usize,
    blank: u32,
    /// The largest id, and whether the table numbers the ids held alone, told by how many there are, about.
    max: u32,
    far: bool,
    made: OnceLock<(Vec<u32>, IdTable)>,
}

impl Numbering {
    /// That of `segs`, whose ids are at least `least`, about, spread over a wide range and seldom the same; the segments
    /// given back when they are not. Their statistics are to be right: no id is over them.
    pub fn of(segs: Vec<Segment>, blank: u32, least: usize) -> Result<Numbering, Vec<Segment>> {
        let Some((rows, about, max)) =
            worth(&segs, least, PUT_OFF.get() as u32).map(|w| (w.rows, w.about, w.max))
        else {
            return Err(segs);
        };
        Ok(Numbering {
            segs: Arc::new(segs),
            rows,
            blank,
            max,
            far: IdTable::is_for_far(max, about),
            made: OnceLock::new(),
        })
    }

    pub(crate) fn segs(&self) -> Arc<Vec<Segment>> {
        Arc::clone(&self.segs)
    }

    /// The distinct ids, in the order the rows first meet them.
    pub fn ids(&self) -> &[u32] {
        &self.made().0
    }

    /// The number of each from 1 on, in that order; 0 for the blank one.
    pub fn table(&self) -> &IdTable {
        &self.made().1
    }

    /// Whether they were found.
    pub fn is_made(&self) -> bool {
        self.made.get().is_some()
    }

    /// The largest id.
    pub fn max_id(&self) -> u32 {
        self.max
    }

    /// Rows of the column: it has no more ids.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Bytes held once they are found, about.
    pub fn bytes(&self) -> usize {
        match self.made.get() {
            Some((ids, table)) => ids.len().saturating_mul(4).saturating_add(table.bytes()),
            None if self.far => self.rows.saturating_mul(12),
            None => self.rows.saturating_add(self.max as usize).saturating_mul(4),
        }
    }

    /// Whether the table numbers the ids held alone ([`IdTable::is_far`]).
    pub fn is_far(&self) -> bool {
        self.far
    }

    /// The ids and their table by a set of those each thread meets, while it is of the nearest caches ([`SPREAD`]): dealing
    /// and sorting the rows takes several times as long then. `None`: they are too far apart, or a worker failed.
    fn by_sets(&self) -> Option<(Vec<u32>, IdTable)> {
        if self.far || self.max as usize >= SPREAD.get() {
            return None;
        }
        let shares = shares(&self.segs).0;
        let each = shares.len().div_ceil(crate::configured_threads().max(1)).max(1);
        let parts: Vec<&[Share<'_>]> = shares.chunks(each).collect();
        let met = pool::map(parts.len(), |i| {
            let part = parts.get(i).copied().unwrap_or_default();
            let rows = part.iter().map(|s| s.rows).fold(0, usize::saturating_add);
            let (mut set, mut ids) = (crate::IdSet::new(self.max, rows), Vec::new());
            let mut fresh = [0u32; BLOCK];
            for share in part {
                share.each(|_, some| set.note_new(some, &mut fresh, &mut ids));
            }
            (ids, set)
        })?;
        // (one that an earlier part met is not new)
        let kept = pool::map(met.len(), |i| {
            let before = met.get(..i).unwrap_or_default();
            let ids = met.get(i).map_or(&[][..], |m| &m.0);
            let new = ids.iter().filter(|id| !before.iter().any(|m| m.1.has(**id)));
            new.copied().collect::<Vec<u32>>()
        })?;
        let ids = pool::joined(kept);
        let max = ids.iter().copied().max()?;
        if IdTable::is_for_far(max, ids.len()) {
            return None;
        }
        let table = IdTable::new(&ids, |k, id| match id == self.blank {
            true => 0,
            false => u32::try_from(k).unwrap_or(u32::MAX).saturating_add(1),
        });
        Some((ids, table))
    }

    fn made(&self) -> &(Vec<u32>, IdTable) {
        self.made.once(|| {
            if let Some(made) = self.by_sets() {
                return made;
            }
            let of = worth(&self.segs, 0, 0);
            if let Some(met) = of.and_then(|of| found(of, self.segs.len(), self.blank, Some(self.far))) {
                return (met.ids, met.table);
            }
            // (a worker failed)
            let (mut set, mut ids) = (crate::IdSet::new(self.max, self.rows), Vec::new());
            for share in shares(&self.segs).0 {
                share.each(|_, some| set.note_new(some, &mut [0; BLOCK], &mut ids));
            }
            let code = |k: usize, id: u32| match id == self.blank {
                true => 0,
                false => u32::try_from(k).unwrap_or(u32::MAX).saturating_add(1),
            };
            let mut order: Vec<(u32, u32)> =
                (0usize..).zip(&ids).map(|(k, id)| (*id, code(k, *id))).collect();
            order.sort_unstable();
            let (ascending, mut codes): (Vec<u32>, Vec<u32>) = order.into_iter().unzip();
            let table = match self.far {
                true => {
                    codes.insert(0, 0);
                    IdTable::of_ascending(ascending, codes)
                }
                false => IdTable::of_every((&ascending, &codes), self.max),
            };
            (ids, table)
        })
    }
}

/// The least and the greatest ids of a column's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extents {
    /// Those of each segment (the first above the second: it has no row).
    pub segments: Vec<(u32, u32)>,
    /// Those of all, the blank one left out (the same: every row is blank).
    pub values: (u32, u32),
    /// Whether some row has the blank one.
    pub blank: bool,
}

/// The extents of the ids of `segs`, read from every row; `None`: a worker failed.
pub fn extents(segs: &[Segment], blank: u32) -> Option<Extents> {
    let (shares, _) = shares(segs);
    let found = pool::map(shares.len(), |i| {
        let (mut all, mut values, mut blanks) = ((u32::MAX, 0u32), (u32::MAX, 0u32), false);
        shares.get(i)?.each(|_, ids| {
            let mut own = (u32::MAX, 0u32);
            for id in ids {
                own = (own.0.min(*id), own.1.max(*id));
            }
            all = (all.0.min(own.0), all.1.max(own.1));
            // (a block over the blank one has none)
            if own.0 > blank {
                values = (values.0.min(own.0), values.1.max(own.1));
                return;
            }
            for id in ids {
                match *id == blank {
                    true => blanks = true,
                    false => values = (values.0.min(*id), values.1.max(*id)),
                }
            }
        });
        Some((all, values, blanks))
    })?;
    let mut out = Extents {
        segments: vec![(u32::MAX, 0); segs.len()],
        values: (u32::MAX, 0),
        blank: false,
    };
    for (s, found) in shares.iter().zip(found) {
        let (all, values, blanks) = found?;
        let of = out.segments.get_mut(s.seg)?;
        *of = (of.0.min(all.0), of.1.max(all.1));
        out.values = (out.values.0.min(values.0), out.values.1.max(values.1));
        out.blank |= blanks;
    }
    Some(out)
}

/// Whether the rows of `segs` meet the ids `first`, `first + 1`… in this order, as those of a dictionary made while
/// they were read: each is one met before or the next. `segments`: the extents of each.
pub fn follow(segs: &[Segment], first: u32, segments: &[(u32, u32)]) -> bool {
    let (shares, _) = shares(segs);
    // (the greatest id of the rows before each share)
    let tops = pool::map(shares.len(), |i| {
        let mut top = 0u32;
        shares
            .get(i)?
            .each(|_, ids| top = ids.iter().fold(top, |t, id| t.max(*id)));
        Some(top)
    });
    let Some(tops) = tops.and_then(|t| t.into_iter().collect::<Option<Vec<u32>>>()) else {
        return false;
    };
    let mut before = first.wrapping_sub(1);
    let starts: Vec<u32> = tops
        .iter()
        .map(|top| {
            let start = before;
            before = before.max(*top);
            start
        })
        .collect();
    let least = segments.iter().map(|s| s.0).min().unwrap_or(0);
    least >= first
        && pool::map(shares.len(), |i| {
            let (Some(share), Some(start)) = (shares.get(i), starts.get(i)) else {
                return false;
            };
            let (mut top, mut all) = (*start, true);
            share.each(|_, ids| {
                for id in ids {
                    // (one over the next is not met in order)
                    all &= *id <= top.wrapping_add(1);
                    top = top.max(*id);
                }
            });
            all
        })
        .is_some_and(|all| all.into_iter().all(|a| a))
}

/// Whether [`follow`] may be true, told by the first rows: most columns whose ids do not follow one another say so there.
pub fn may_follow(segs: &[Segment], first: u32) -> bool {
    let (shares, _) = shares(segs);
    let (mut top, mut all) = (first.wrapping_sub(1), true);
    if let Some(share) = shares.first() {
        share.each(|_, ids| {
            for id in ids {
                all &= first <= *id && *id <= top.wrapping_add(1);
                top = top.max(*id);
            }
        });
    }
    all
}

/// The bits of the 64 rows from `row` on.
fn rows_from(bits: &[AtomicU64], row: usize) -> u64 {
    let word = |w: usize| bits.get(w).map_or(0, |b| b.load(Ordering::Relaxed));
    let (w, shift) = (row / 64, row % 64);
    match shift {
        0 => word(w),
        _ => word(w) >> shift | word(w.saturating_add(1)) << (64 - shift),
    }
}

/// The rows of a share by the range their id is in, each `id << 32 | row`.
struct Dealt {
    pairs: Vec<u64>,
    /// Where each range starts among them, and their number.
    starts: Vec<u32>,
    ends: (u32, u32),
}

impl Dealt {
    fn of(&self, range: usize) -> Option<&[u64]> {
        let (from, to) = (self.starts.get(range)?, self.starts.get(range.saturating_add(1))?);
        self.pairs.get(*from as usize..*to as usize)
    }
}

fn deal(share: &Share<'_>, cuts: &[u32]) -> Dealt {
    let mut ends = (u32::MAX, 0u32);
    let mut met: Vec<(u64, u8)> = Vec::with_capacity(share.rows);
    let mut starts = vec![0u32; cuts.len().saturating_add(2)];
    share.each(|from, ids| {
        // (the rows are fewer than 32 bits count, the ranges no more than 8 bits do)
        for (row, id) in (from as u32..).zip(ids) {
            ends = (ends.0.min(*id), ends.1.max(*id));
            let range = cuts.partition_point(|c| c <= id);
            if let Some(n) = starts.get_mut(range.saturating_add(1)) {
                *n = n.saturating_add(1);
            }
            met.push((u64::from(*id) << 32 | u64::from(row), range as u8));
        }
    });
    let mut sum = 0u32;
    for n in &mut starts {
        sum = sum.saturating_add(*n);
        *n = sum;
    }
    let mut next = starts.clone();
    let mut pairs = vec![0u64; met.len()];
    for (pair, range) in met {
        if let Some(at) = next.get_mut(usize::from(range)) {
            if let Some(to) = pairs.get_mut(*at as usize) {
                *to = pair;
            }
            *at = at.saturating_add(1);
        }
    }
    Dealt { pairs, starts, ends }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::IdSet;

    fn draws(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) % n
        }
    }

    /// The ids, their table and the ends of the segments are those the rows give one after the other, whatever the
    /// segments: packed, runs, rows in order, the blank id among them.
    #[test]
    fn many_ids_are_numbered_as_the_rows_meet_them() {
        let mut below = draws(0x9E37_79B9_7F4A_7C15);
        let mut told = 0;
        for round in 0..60u64 {
            let far = 1 << (14 + below(17));
            let base = below(1000) as u32 + 3;
            let mut segs = Vec::new();
            let mut all: Vec<u32> = Vec::new();
            for _ in 0..1 + below(5) {
                let n = 1 + below(3_000) as usize;
                let run = 1 + (below(3) * below(200)) as usize;
                let mut ids: Vec<u32> = Vec::new();
                while ids.len() < n {
                    let id = match below(40) {
                        0 => 2,
                        // (some ids come again, in this segment and in others)
                        1..=4 if !all.is_empty() => all[below(all.len() as u64) as usize],
                        // (most of them are small)
                        5..=20 => base + below(1 + far / 64) as u32,
                        _ => base + below(far) as u32,
                    };
                    let rows = run.min(n - ids.len());
                    ids.extend(std::iter::repeat_n(id, rows));
                }
                if round % 7 == 3 {
                    ids.sort_unstable();
                }
                segs.push(Segment::of_ids(&ids));
                all.extend(ids);
            }
            let Some(got) = first_met(&segs, 2, 256) else {
                continue;
            };
            told += 1;
            let mut set = IdSet::new(u32::MAX >> 1, all.len());
            let mut want = Vec::new();
            for b in all.chunks(500) {
                set.note_new(b, &mut [0; 500], &mut want);
            }
            assert_eq!(got.ids, want, "round {round}");
            let table = IdTable::new(&want, |k, id| if id == 2 { 0 } else { k as u32 + 1 });
            assert_eq!(got.table, table, "round {round}");
            let mut at = 0;
            for (s, (lo, hi)) in segs.iter().zip(&got.ranges) {
                let ids = &all[at..at + s.rows];
                assert_eq!((ids.iter().min(), ids.iter().max()), (Some(lo), Some(hi)));
                at += s.rows;
            }
            // found when they are asked for, by a column whose rows are read without them
            let later = Numbering::of(segs.clone(), 2, 256).unwrap();
            assert!(!later.is_made());
            let packed = crate::Packed::numbered_later(Arc::new(later));
            let now = crate::Packed::with_ids(segs, got.table);
            let n = all.len();
            let (mut a, mut b) = (vec![0; n], vec![0; n]);
            packed.fill_ids(0, &mut a);
            assert!(a == all && packed.knows_ids());
            assert!(
                !packed.numbering().unwrap().is_made(),
                "the ids of the rows need no number"
            );
            packed.fill(0, &mut a);
            now.fill(0, &mut b);
            assert_eq!(a, b);
            assert_eq!(packed.numbering().unwrap().ids(), want);
            assert_eq!(packed.places(), packed.lut().len());
            for id in [0, 2, 3, want[0], u32::MAX >> 1] {
                assert_eq!(packed.code_of(id), now.code_of(id));
            }
        }
        assert!(told > 10, "{told}");
    }

    /// Ids near enough for a set of each thread's are numbered as the rows meet them too, without a sort.
    #[test]
    fn near_ids_are_numbered_by_sets_as_the_rows_meet_them() {
        let mut below = draws(0x5151_7171_9191);
        let mut told = 0;
        for round in 0..60u64 {
            let many = 700 + below(3_000);
            let all: Vec<u32> = (0..2_000 + below(20_000))
                .map(|_| match below(50) {
                    0 => 2,
                    _ => 3 + below(many) as u32,
                })
                .collect();
            let segs: Vec<Segment> = all
                .chunks(1 + below(6_000) as usize)
                .map(Segment::of_ids)
                .collect();
            let Ok(later) = Numbering::of(segs, 2, 256) else {
                continue;
            };
            told += 1;
            let (ids, table) = later.by_sets().unwrap();
            let (mut set, mut want) = (IdSet::new(u32::MAX >> 1, all.len()), Vec::new());
            for b in all.chunks(500) {
                set.note_new(b, &mut [0; 500], &mut want);
            }
            assert_eq!(ids, want, "round {round}");
            let code = |k: usize, id| if id == 2 { 0 } else { k as u32 + 1 };
            assert_eq!(table, IdTable::new(&want, code), "round {round}");
            assert_eq!(later.ids(), want);
        }
        assert!(told > 10, "{told}");
    }

    /// The extents of ids are theirs, and ids are said to follow one another when the rows meet them so, and only then.
    #[test]
    fn extents_and_order_are_those_of_the_rows() {
        let mut below = draws(0xABCD_1234_5678);
        let (mut followed, mut not) = (0, 0);
        for round in 0..200u64 {
            let first = 3u32;
            let (mut next, mut all) = (first, Vec::new());
            let blanks = round % 4 == 1;
            for _ in 0..1 + below(2_000) {
                match below(4) {
                    0 if next > first => all.push(first + below(u64::from(next - first)) as u32),
                    1 if blanks => all.push(2),
                    _ => {
                        all.push(next);
                        next += 1;
                    }
                }
            }
            if round % 4 == 2 {
                let (a, b) = (below(all.len() as u64) as usize, below(all.len() as u64) as usize);
                all.swap(a, b);
            }
            let segs: Vec<Segment> = all.chunks(1 + below(900) as usize).map(Segment::of_ids).collect();
            let got = extents(&segs, 2).unwrap();
            let values: Vec<u32> = all.iter().copied().filter(|id| *id != 2).collect();
            let ends = |v: &[u32]| {
                (
                    v.iter().copied().min().unwrap_or(u32::MAX),
                    v.iter().copied().max().unwrap_or(0),
                )
            };
            assert_eq!(got.values, ends(&values));
            assert_eq!(got.blank, values.len() < all.len());
            let mut at = 0;
            for (s, e) in segs.iter().zip(&got.segments) {
                assert_eq!(*e, ends(&all[at..at + s.rows]));
                at += s.rows;
            }
            let mut top = first - 1;
            let want = all.iter().all(|id| {
                let fits = *id >= first && *id <= top + 1;
                top = top.max(*id);
                fits
            });
            assert_eq!(follow(&segs, first, &got.segments), want, "round {round}");
            followed += usize::from(want);
            not += usize::from(!want);
        }
        assert!(followed > 50 && not > 50, "{followed} {not}");
    }

    /// Few ids, however far apart, are left to a set of them.
    #[test]
    fn a_few_ids_are_not_sorted() {
        let mut below = draws(7);
        let ids: Vec<u32> = (0..20_000).map(|_| 3 + 7_000_003 * below(200) as u32).collect();
        assert!(first_met(&[Segment::of_ids(&ids)], 2, 256).is_none());
    }
}
