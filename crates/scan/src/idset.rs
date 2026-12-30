//! The data ids met so far by a reader of a column: a bit for each number up to the largest, or, when
//! the rows are few beside that range, a hash table of those met.
//!
//! The bits of ids up to 2^30 take 128 MB, for each thread that reads: keys of nine digits cost that much
//! whatever their number, though a column has at most as many ids as rows.
//!
//! Role: index column (fast-path)

use bicraft_env::seams::Seam;
use std::hash::BuildHasher as _;

/// Bits a set always takes, met or not (1 MB).
const NEAR_BITS: Seam = Seam::new("scan::idset::NEAR_BITS", 1 << 23);

/// Bits for each row from which the ids are hashed: an id takes two to four slots of 32 bits.
const FAR: Seam = Seam::new("scan::idset::FAR", 16);

/// A slot that holds no id (data ids are below 2^31).
const EMPTY: u32 = u32::MAX;

/// See the module documentation.
#[derive(Debug)]
pub struct IdSet(Held);

#[derive(Debug)]
enum Held {
    Bits(Vec<u64>),
    Hashed(Hashed),
}

#[derive(Debug)]
struct Hashed {
    /// The ids, each in the first free slot from its own on; a power of two, at least half of them empty.
    slots: Vec<u32>,
    held: usize,
    /// Odd and drawn for each set, so that no file can be made whose ids all share a slot (multiply-shift
    /// hashing, Dietzfelbinger et al., J. Algorithms 1997).
    by: u64,
}

impl Hashed {
    fn new() -> Hashed {
        Hashed {
            slots: vec![EMPTY; 1 << 10],
            held: 0,
            by: std::collections::hash_map::RandomState::new().hash_one(0u8) | 1,
        }
    }

    /// The slot `id` is in, or the empty one it would take.
    #[inline]
    fn slot(&self, id: u32) -> usize {
        let mask = self.slots.len().wrapping_sub(1);
        let mut at = (u64::from(id).wrapping_mul(self.by) >> 32) as usize & mask;
        // (at least half of the slots are empty: the loop ends)
        while self.slots.get(at).is_some_and(|s| *s != id && *s != EMPTY) {
            at = at.wrapping_add(1) & mask;
        }
        at
    }

    /// Whether `id` was not held yet; it is now.
    #[inline]
    fn insert(&mut self, id: u32) -> bool {
        let at = self.slot(id);
        let Some(slot) = self.slots.get_mut(at).filter(|s| **s == EMPTY) else {
            return false;
        };
        *slot = id;
        self.held = self.held.saturating_add(1);
        if self.held.saturating_mul(2) > self.slots.len() {
            let wider = vec![EMPTY; self.slots.len().saturating_mul(4)];
            for id in std::mem::replace(&mut self.slots, wider) {
                if id != EMPTY {
                    let at = self.slot(id);
                    if let Some(s) = self.slots.get_mut(at) {
                        *s = id;
                    }
                }
            }
        }
        true
    }
}

impl IdSet {
    /// An empty set for the ids of `rows` rows, `max_id` at most.
    pub fn new(max_id: u32, rows: usize) -> IdSet {
        let ids = (max_id as usize).saturating_add(1);
        IdSet(if ids <= NEAR_BITS.get() || ids / FAR.get() <= rows {
            Held::Bits(vec![0; ids.div_ceil(64)])
        } else {
            Held::Hashed(Hashed::new())
        })
    }

    /// Whether `id` was met.
    #[inline]
    pub fn has(&self, id: u32) -> bool {
        match &self.0 {
            Held::Bits(bits) => bits
                .get(id as usize / 64)
                .is_some_and(|w| (w >> (id % 64)) & 1 != 0),
            Held::Hashed(h) => id != EMPTY && h.slots.get(h.slot(id)).is_some_and(|s| *s == id),
        }
    }

    /// Appends to `out` the ids of `ids` not met yet, and adds them to the set; `fresh`: room for as many. An
    /// id past the largest the set was made for is left out where it has no bit.
    pub fn note_new(&mut self, ids: &[u32], fresh: &mut [u32], out: &mut Vec<u32>) {
        match &mut self.0 {
            // no branch depends on the data: each id is written, and kept when it is new
            Held::Bits(bits) => {
                let mut n = 0usize;
                for id in ids {
                    if let (Some(x), Some(slot)) = (bits.get_mut(*id as usize / 64), fresh.get_mut(n)) {
                        *slot = *id;
                        n = n.saturating_add(usize::from((*x >> (id % 64)) & 1 == 0));
                        *x |= 1u64 << (id % 64);
                    }
                }
                out.extend_from_slice(fresh.get(..n).unwrap_or_default());
            }
            Held::Hashed(h) => out.extend(ids.iter().filter(|id| **id != EMPTY && h.insert(**id))),
        }
    }

    /// Whether every id of `lo..=hi` was met; `false` for a range too wide to look at after each block,
    /// and for hashed ids, which are few beside their range.
    pub fn all_met(&self, lo: u32, hi: u32) -> bool {
        let Held::Bits(bits) = &self.0 else {
            return false;
        };
        let (first, last) = (lo as usize / 64, hi as usize / 64);
        let (from, to) = (!0u64 << (lo % 64), !0u64 >> (63 - hi % 64));
        last.saturating_sub(first) < 64
            && bits.get(first..=last).is_some_and(|words| {
                words.iter().enumerate().all(|(i, w)| {
                    let a = if i == 0 { from } else { !0 };
                    let b = if first + i == last { to } else { !0 };
                    !w & a & b == 0
                })
            })
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        match &self.0 {
            Held::Bits(bits) => bits.len().saturating_mul(8),
            Held::Hashed(h) => h.slots.len().saturating_mul(4),
        }
    }
}

#[cfg(test)]
#[path = "idset_tests.rs"]
mod tests;
