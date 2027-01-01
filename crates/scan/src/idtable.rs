//! The code of each data id of a compressed column, in a table sized by the ids the column holds
//! when they lie far apart, not by the largest of them.
//!
//! A value-encoded column's data ids are offsets from its smallest value: 20,000 order numbers
//! 7,000 apart reach 140 million. A table with an entry for each id would take 560 MB, and each
//! grouped scan makes another like it. Far apart, the ids held are numbered in ascending order
//! (their *places*, from 1; 0 stands for any other id), and every table has an entry for each
//! place. An id's place is found among the few ids that share its highest bits: they are cut into
//! about as many buckets as there are ids. Nothing here is as long as the ids' range.
//!
//! Role: index column (fast-path)

use crate::pool::Once as _;
use bicraft_env::seams::Seam;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// Ids a table always has an entry for each of, held or not.
const NEAR_IDS: Seam = Seam::new("scan::idtable::NEAR_IDS", 1 << 20);

/// Ids for each one held from which they are far apart.
const FAR: Seam = Seam::new("scan::idtable::FAR", 16);

/// Ids from which every thread writes the table.
const MANY: Seam = Seam::new("scan::idtable::MANY", if cfg!(test) { 1 << 8 } else { 1 << 20 });

/// Ids a thread writes at once.
const SHARE: Seam = Seam::new("scan::idtable::SHARE", if cfg!(test) { 1 << 6 } else { 1 << 16 });

/// Ids of a bucket looked at one after the other; in a longer one they are searched by halves.
const FEW: Seam = Seam::new("scan::idtable::FEW", 8);

/// Entries of a table that stays in the nearest cache: reading them costs less than computing the codes.
const NEAR_CODES: Seam = Seam::new("scan::idtable::NEAR_CODES", if cfg!(test) { 0 } else { 1 << 12 });

/// Which ids are held, in its own allocation: a table is part of every column, few have one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Far {
    /// Ascending: the one at `k` has place `k + 1`.
    ids: Box<[u32]>,
    /// Where the ids of each bucket start among them, and one more entry, their number.
    starts: Box<[u32]>,
    /// An id's bucket is what this shift leaves of it.
    shift: u32,
}

impl Far {
    /// What the bucket of an id takes of it, for `ids` of them up to `max`: about as many buckets as ids, a quarter of
    /// them for millions, whose buckets would take as much memory as they do.
    fn shift(ids: usize, max: u32) -> u32 {
        let bits = u32::BITS - max.leading_zeros();
        let wanted = ids.next_power_of_two().trailing_zeros();
        let wanted = if ids >= MANY.get() {
            wanted.saturating_sub(2)
        } else {
            wanted
        };
        bits.saturating_sub(wanted).min(31)
    }

    /// The distinct ids `ids`, in ascending order.
    fn of_ascending(ids: Vec<u32>) -> Far {
        let max = ids.last().copied().unwrap_or(0);
        let shift = Self::shift(ids.len(), max);
        let buckets = ((max >> shift) as usize).saturating_add(2);
        let starts = crate::pool::filled(buckets, |from, out: &mut [u32]| {
            let below = |id: &u32, bucket: usize| ((*id >> shift) as usize) < bucket;
            let mut at = ids.partition_point(|id| below(id, from));
            for (start, bucket) in out.iter_mut().zip(from..) {
                while ids.get(at).is_some_and(|id| below(id, bucket)) {
                    at = at.saturating_add(1);
                }
                *start = u32::try_from(at).unwrap_or(u32::MAX);
            }
        });
        Far {
            ids: ids.into_boxed_slice(),
            starts: starts.into_boxed_slice(),
            shift,
        }
    }

    /// The distinct ids `ids`, the largest `max`, and the position each had among them.
    fn new(ids: &[u32], max: u32) -> (Far, Vec<u32>) {
        if ids.len() >= MANY.get() {
            let mut dealt: Vec<u64> = (0u64..)
                .zip(ids)
                .map(|(k, id)| u64::from(*id) << 32 | k)
                .collect();
            crate::pool::sort(&mut dealt);
            let ascending = dealt.iter().map(|d| (d >> 32) as u32).collect();
            return (
                Self::of_ascending(ascending),
                dealt.into_iter().map(|d| d as u32).collect(),
            );
        }
        let shift = Self::shift(ids.len(), max);
        // (each one's bucket is counted, then the ids are dealt to them: a pass each)
        let mut starts = vec![0u32; ((max >> shift) as usize).saturating_add(2)];
        for id in ids {
            if let Some(n) = starts.get_mut(((id >> shift) as usize).saturating_add(1)) {
                *n = n.saturating_add(1);
            }
        }
        let mut sum = 0u32;
        for n in &mut starts {
            sum = sum.saturating_add(*n);
            *n = sum;
        }
        let mut next = starts.clone();
        let mut dealt = vec![0u64; ids.len()];
        for (k, id) in (0u32..).zip(ids) {
            if let Some(at) = next.get_mut((id >> shift) as usize) {
                if let Some(to) = dealt.get_mut(*at as usize) {
                    *to = u64::from(*id) << 32 | u64::from(k);
                }
                *at = at.saturating_add(1);
            }
        }
        for ends in starts.windows(2) {
            if let [from, to] = ends
                && to.saturating_sub(*from) > 1
                && let Some(bucket) = dealt.get_mut(*from as usize..*to as usize)
            {
                bucket.sort_unstable();
            }
        }
        let far = Far {
            ids: dealt.iter().map(|d| (d >> 32) as u32).collect(),
            starts: starts.into_boxed_slice(),
            shift,
        };
        (far, dealt.into_iter().map(|d| d as u32).collect())
    }

    /// The place of `id`: 0 when it is not held.
    #[inline]
    fn place(&self, id: u32) -> u32 {
        let bucket = (id >> self.shift) as usize;
        let (Some(from), Some(to)) = (self.starts.get(bucket), self.starts.get(bucket.wrapping_add(1)))
        else {
            return 0;
        };
        let held = self.ids.get(*from as usize..*to as usize).unwrap_or(&[]);
        let at = if held.len() <= FEW.get() {
            held.iter().position(|h| *h == id)
        } else {
            held.binary_search(&id).ok()
        };
        // (as many places as ids, which 32 bits number)
        at.map_or(0, |at| from.wrapping_add(at as u32).wrapping_add(1))
    }

    /// How many ids held are below `id`, or at most `id`.
    fn before(&self, id: u32, with: bool) -> u32 {
        self.ids.partition_point(|h| *h < id || (with && *h == id)) as u32
    }
}

/// The codes of `len` places, that of each of `ids` given by `code`, written by every thread: millions of ids in
/// no order wait for the memory at each, which the threads do at once. `None`: no pool.
fn written_by_all(ids: &[u32], len: usize, code: &(impl Fn(usize, u32) -> u32 + Sync)) -> Option<Vec<u32>> {
    let places: Vec<AtomicU32> = std::iter::repeat_with(AtomicU32::default).take(len).collect();
    crate::pool::map(ids.len().div_ceil(SHARE.get()), |s| {
        let from = s.saturating_mul(SHARE.get());
        let share = ids.get(from..).unwrap_or_default();
        for (k, id) in (from..).zip(share.iter().take(SHARE.get())) {
            if let Some(place) = places.get(*id as usize) {
                place.store(code(k, *id), Ordering::Relaxed);
            }
        }
    })?;
    let read = |at: usize| places.get(at).map_or(0, |p| p.load(Ordering::Relaxed));
    Some(crate::pool::table(len, read))
}

/// The code of each data id (see the module documentation).
#[derive(Debug, Clone, Default)]
pub struct IdTable {
    /// The code of each place: made when somebody asks for all of them, for a table of [`IdTable::following`]. Four bytes a
    /// value of a column of a hundred million are not held for the questions that look for some.
    codes: OnceLock<Box<[u32]>>,
    /// The places.
    len: usize,
    /// `None`: an id is its own place.
    held: Option<Box<Far>>,
    /// `k` when the code of every id is what it is above `k` (0 up to it): a dictionary whose values are
    /// all used. No entry has to be read then.
    above: Option<u32>,
}

impl PartialEq for IdTable {
    fn eq(&self, other: &IdTable) -> bool {
        let told = |t: &IdTable| (t.len, t.above);
        // (two that say the same of every id have the same entries)
        told(self) == told(other)
            && self.held == other.held
            && (self.above.is_some() || self.codes() == other.codes())
    }
}

impl Eq for IdTable {}

impl From<Vec<u32>> for IdTable {
    /// The code of each id, one entry for each.
    fn from(codes: Vec<u32>) -> IdTable {
        let zeros = codes.iter().take_while(|c| **c == 0).count();
        let follow = codes.iter().skip(zeros).zip(1u32..).all(|(c, k)| *c == k);
        IdTable {
            above: u32::try_from(zeros)
                .ok()
                .and_then(|z| z.checked_sub(1))
                .filter(|_| follow && zeros < codes.len() && codes.len() > NEAR_CODES.get()),
            len: codes.len(),
            codes: OnceLock::from(codes.into_boxed_slice()),
            held: None,
        }
    }
}

impl IdTable {
    /// The table of the ids below `len`, the code of each what it is above `below`, 0 up to it: nothing is written for it
    /// until somebody asks for [`IdTable::codes`].
    pub fn following(below: u32, len: usize) -> IdTable {
        if len <= NEAR_CODES.get() || len <= (below as usize).saturating_add(1) {
            return Self::entries_above(below, len).into();
        }
        IdTable {
            above: Some(below),
            len,
            codes: OnceLock::new(),
            held: None,
        }
    }

    /// The entries of such a table, written by every thread.
    fn entries_above(below: u32, len: usize) -> Vec<u32> {
        crate::pool::filled(len, |from, out: &mut [u32]| {
            for (code, id) in out.iter_mut().zip(from..) {
                *code = u32::try_from(id).unwrap_or(u32::MAX).saturating_sub(below);
            }
        })
    }

    /// Whether the table of `ids` distinct ids up to `max` numbers those held, not every one.
    pub(crate) fn is_for_far(max: u32, ids: usize) -> bool {
        let len = (max as usize).saturating_add(1);
        len > NEAR_IDS.get() && len / FAR.get() > ids
    }

    /// [`IdTable::new`] of ids far apart, in ascending order, `codes` having 0, then that of each.
    pub(crate) fn of_ascending(ids: Vec<u32>, codes: Vec<u32>) -> IdTable {
        IdTable {
            len: codes.len(),
            codes: OnceLock::from(codes.into_boxed_slice()),
            held: Some(Box::new(Far::of_ascending(ids))),
            above: None,
        }
    }

    /// The table with an entry for each id up to `max`: `codes` are those of `ids`, in ascending order.
    pub(crate) fn of_every((ids, codes): (&[u32], &[u32]), max: u32) -> IdTable {
        let len = (max as usize).saturating_add(1);
        let table = crate::pool::filled(len, |from, out: &mut [u32]| {
            let first = ids.partition_point(|id| (*id as usize) < from);
            for (id, code) in ids.iter().zip(codes).skip(first) {
                match out.get_mut((*id as usize).wrapping_sub(from)) {
                    Some(o) => *o = *code,
                    None => break,
                }
            }
        });
        table.into()
    }

    /// The table of the distinct data ids `ids`, `code` giving the code of the `k`-th one; any other
    /// id has code 0.
    pub fn new(ids: &[u32], code: impl Fn(usize, u32) -> u32 + Sync) -> IdTable {
        let len = ids.iter().max().map_or(0, |m| *m as usize).saturating_add(1);
        if !Self::is_for_far((len - 1) as u32, ids.len()) {
            if ids.len() >= MANY.get()
                && let Some(codes) = written_by_all(ids, len, &code)
            {
                return codes.into();
            }
            let mut codes = vec![0u32; len];
            for (k, id) in ids.iter().enumerate() {
                if let Some(c) = codes.get_mut(*id as usize) {
                    *c = code(k, *id);
                }
            }
            return codes.into();
        }
        let (far, from) = Far::new(ids, (len - 1) as u32);
        let of = |(id, k): (&u32, &u32)| code(*k as usize, *id);
        let codes: Box<[u32]> = std::iter::once(0)
            .chain(far.ids.iter().zip(&from).map(of))
            .collect();
        IdTable {
            len: codes.len(),
            codes: OnceLock::from(codes),
            held: Some(Box::new(far)),
            above: None,
        }
    }

    /// The code of each place.
    pub fn codes(&self) -> &[u32] {
        self.codes.once(|| match self.above {
            Some(below) => Self::entries_above(below, self.len).into_boxed_slice(),
            None => Box::default(),
        })
    }

    /// How many places there are.
    pub fn places_len(&self) -> usize {
        self.len
    }

    /// `k` when the code of every id is what it is above `k`, 0 up to it.
    pub(crate) fn above(&self) -> Option<u32> {
        self.above
    }

    /// The code of a place.
    #[inline]
    pub(crate) fn at(&self, place: u32) -> u32 {
        match self.above {
            Some(k) if (place as usize) < self.len => place.saturating_sub(k),
            Some(_) => 0,
            None => self.codes().get(place as usize).copied().unwrap_or(0),
        }
    }

    /// Whether the places are not the ids themselves.
    pub fn is_far(&self) -> bool {
        self.held.is_some()
    }

    /// The place of `id`. The places of the ids held ascend as they do.
    #[inline]
    pub fn place(&self, id: u32) -> u32 {
        match &self.held {
            Some(far) => far.place(id),
            None => id,
        }
    }

    /// Each id's place, in place of it.
    pub(crate) fn places(&self, ids: &mut [u32]) {
        if let Some(far) = &self.held {
            for id in ids {
                *id = far.place(*id);
            }
        }
    }

    /// Each place's code, in place of it.
    pub(crate) fn codes_at(&self, places: &mut [u32]) {
        // (each id is its own place then)
        if let Some(k) = self.above {
            // (an id past the table is no value's)
            let last = u32::try_from(self.len).unwrap_or(u32::MAX);
            for p in places {
                *p = if *p < last { p.saturating_sub(k) } else { 0 };
            }
            return;
        }
        let codes = self.codes();
        for p in places {
            *p = codes.get(*p as usize).copied().unwrap_or(0);
        }
    }

    /// The places of the ids held among `lo..=hi`, the first and the last (the first after the last:
    /// none is).
    pub(crate) fn places_within(&self, lo: u32, hi: u32) -> (u32, u32) {
        match &self.held {
            Some(far) => (far.before(lo, false).saturating_add(1), far.before(hi, true)),
            None => (lo, hi),
        }
    }

    /// The code of `id` (0 for one the column does not hold).
    #[inline]
    pub fn code(&self, id: u32) -> u32 {
        self.at(self.place(id))
    }

    /// The ids that have an entry and their codes, ascending.
    pub fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let near = match self.held {
            Some(_) => 0,
            None => self.len,
        };
        let far = self.held.iter().flat_map(|far| far.ids.iter().copied());
        let far = far.zip((1u32..).map(|place| self.at(place)));
        (0u32..).take(near).map(|id| (id, self.at(id))).chain(far)
    }

    /// Bytes held, those of the entries not made yet among them: what holds a column asks once.
    pub fn bytes(&self) -> usize {
        let held = self
            .held
            .as_ref()
            .map_or(0, |far| far.ids.len().saturating_add(far.starts.len()));
        self.len.saturating_add(held).saturating_mul(4)
    }
}

#[cfg(test)]
#[path = "idtable_tests.rs"]
mod tests;
