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

/// Ids a table always has an entry for each of, held or not.
const NEAR_IDS: usize = 1 << 20;

/// Ids for each one held from which they are far apart.
const FAR: usize = 16;

/// Ids of a bucket looked at one after the other; in a longer one they are searched by halves.
const FEW: usize = 8;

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
    /// The distinct ids `ids`, the largest `max`, and the position each had among them.
    fn new(ids: &[u32], max: u32) -> (Far, Vec<u32>) {
        let bits = u32::BITS - max.leading_zeros();
        let wanted = ids.len().next_power_of_two().trailing_zeros();
        let shift = bits.saturating_sub(wanted).min(31);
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
        let at = if held.len() <= FEW {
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

/// The code of each data id (see the module documentation).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdTable {
    /// The code of each place.
    codes: Box<[u32]>,
    /// `None`: an id is its own place.
    held: Option<Box<Far>>,
}

impl From<Vec<u32>> for IdTable {
    /// The code of each id, one entry for each.
    fn from(codes: Vec<u32>) -> IdTable {
        IdTable {
            codes: codes.into_boxed_slice(),
            held: None,
        }
    }
}

impl IdTable {
    /// The table of the distinct data ids `ids`, `code` giving the code of the `k`-th one; any other
    /// id has code 0.
    pub fn new(ids: &[u32], code: impl Fn(usize, u32) -> u32) -> IdTable {
        let len = ids.iter().max().map_or(0, |m| *m as usize).saturating_add(1);
        if len <= NEAR_IDS || len / FAR <= ids.len() {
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
        let codes = std::iter::once(0).chain(far.ids.iter().zip(&from).map(of));
        IdTable {
            codes: codes.collect(),
            held: Some(Box::new(far)),
        }
    }

    /// The code of each place.
    pub fn codes(&self) -> &[u32] {
        &self.codes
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

    /// Each id's code, in place of it.
    pub(crate) fn to_codes(&self, ids: &mut [u32]) {
        self.places(ids);
        self.codes_at(ids);
    }

    /// Each place's code, in place of it.
    pub(crate) fn codes_at(&self, places: &mut [u32]) {
        for p in places {
            *p = self.codes.get(*p as usize).copied().unwrap_or(0);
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
        self.codes.get(self.place(id) as usize).copied().unwrap_or(0)
    }

    /// The ids that have an entry and their codes, ascending.
    pub fn iter(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let near = match self.held {
            Some(_) => &[][..],
            None => &self.codes[..],
        };
        let far = self.held.iter().flat_map(|far| far.ids.iter().copied());
        let far = far.zip(self.codes.iter().skip(1).copied());
        (0u32..).zip(near.iter().copied()).chain(far)
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        let held = self
            .held
            .as_ref()
            .map_or(0, |far| far.ids.len().saturating_add(far.starts.len()));
        self.codes.len().saturating_add(held).saturating_mul(4)
    }
}

#[cfg(test)]
#[path = "idtable_tests.rs"]
mod tests;
