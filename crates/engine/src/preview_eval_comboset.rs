//! A set of combinations of codes, each one number (`docs/dev/storage-engine.md`, "Filters on several
//! columns together"): which rows of a table hold one of the pairs a visual filtered by a measure keeps.
//! Role: filter row column (fast-path)
//!
//! A combination of codes is a number, as the digits of one: its columns' sizes are the bases. The
//! numbers kept are sorted; the rows are read by blocks on every thread, each column's codes through a
//! table by code where another table is reached, and each row's number is looked up in a bit for every
//! number there can be, or in a table of those kept when these are few beside them.

use std::sync::{Arc, OnceLock};

use bicraft_scan as scan;
use bicraft_scan::pool::Once as _;

use super::super::store::ColData;
use super::storage::Lut;
use crate::preview::limit;

/// Rows of a block.
const BLOCK: usize = 1024;

/// Rows a task tests.
const CHUNK: usize = limit(1 << 16, 128);

/// Most numbers there can be for a bit each, for each one kept.
const BITS_EACH: u64 = limit(256, 4) as u64;

/// Numbers there can be for which bits are always taken, and never.
const FEW_BITS: u64 = limit(1 << 20, 64) as u64;
const MOST_BITS: u64 = 1 << 29;

/// The combinations of codes of several columns.
#[derive(Debug)]
pub(super) struct ComboSet {
    /// How many codes each column has.
    cards: Vec<u64>,
    /// The number of each combination, in ascending order, each once.
    ids: Vec<u64>,
    found: OnceLock<Found>,
}

/// How a number is looked up.
#[derive(Debug)]
enum Found {
    Bits(Vec<u64>),
    /// Open addressing: a power of two slots, half of them free or more.
    Slots {
        shift: u32,
        slots: Vec<u64>,
    },
}

/// No combination has this number: there are fewer.
const FREE: u64 = u64::MAX;

/// What gives a row's code in one of the columns.
pub(super) enum Read {
    /// The code of its value in the column, through a table by code when it leads to another table.
    Code(Arc<ColData>, Option<Arc<Lut>>),
    /// The code the column has in the row of another table that it leads to.
    Led(Arc<ColData>, Arc<Vec<u32>>),
}

fn slot_of(id: u64, shift: u32) -> usize {
    (id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> shift) as usize
}

impl Found {
    fn of(all: u64, ids: &[u64]) -> Found {
        if all <= FEW_BITS || all <= MOST_BITS && all <= BITS_EACH.saturating_mul(ids.len() as u64) {
            let mut bits = vec![0u64; ((all / 64) as usize).saturating_add(1)];
            for id in ids {
                if let Some(w) = bits.get_mut((id / 64) as usize) {
                    *w |= 1 << (id % 64);
                }
            }
            return Found::Bits(bits);
        }
        let len = ids.len().saturating_mul(2).max(16).next_power_of_two();
        let shift = 64u32.saturating_sub(len.trailing_zeros());
        let mut slots = vec![FREE; len];
        for id in ids {
            let mut at = slot_of(*id, shift);
            while slots.get(at).is_some_and(|s| *s != FREE) {
                at = at.saturating_add(1) & len.saturating_sub(1);
            }
            if let Some(s) = slots.get_mut(at) {
                *s = *id;
            }
        }
        Found::Slots { shift, slots }
    }

    fn holds(&self, id: u64) -> bool {
        match self {
            Found::Bits(bits) => bits
                .get((id / 64) as usize)
                .is_some_and(|w| w >> (id % 64) & 1 == 1),
            Found::Slots { shift, slots } => {
                let last = slots.len().saturating_sub(1);
                let mut at = slot_of(id, *shift);
                loop {
                    match slots.get(at) {
                        Some(s) if *s == id => return true,
                        Some(&FREE) | None => return false,
                        Some(_) => at = at.saturating_add(1) & last,
                    }
                }
            }
        }
    }
}

impl ComboSet {
    /// The combinations whose codes are `columns`, a list for each column, which has `cards` codes. `None`:
    /// they have more numbers than 64 bits hold, or a code is past them.
    pub(super) fn of(cards: Vec<u64>, columns: &[&[u32]]) -> Option<ComboSet> {
        cards.iter().try_fold(1u64, |a, c| a.checked_mul(*c))?;
        let len = columns.iter().map(|c| c.len()).min()?;
        if columns.len() != cards.len() {
            return None;
        }
        let mut ids = vec![0u64; len];
        for (codes, card) in columns.iter().zip(&cards) {
            for (id, code) in ids.iter_mut().zip(*codes) {
                let code = u64::from(*code);
                if code >= *card {
                    return None;
                }
                *id = id.wrapping_mul(*card).wrapping_add(code);
            }
        }
        // (a grouping lists its combinations in order more often than not)
        if !ids.is_sorted() {
            ids.sort_unstable();
        }
        ids.dedup();
        Some(ComboSet {
            cards,
            ids,
            found: OnceLock::new(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    pub(super) fn ids(&self) -> &[u64] {
        &self.ids
    }

    pub(super) fn bytes(&self) -> usize {
        self.ids.len().saturating_mul(32)
    }

    /// The codes of each column, a list for each.
    pub(super) fn columns(&self) -> Vec<Vec<u32>> {
        let mut left = self.ids.clone();
        let mut out: Vec<Vec<u32>> = Vec::with_capacity(self.cards.len());
        for card in self.cards.iter().rev() {
            let card = (*card).max(1);
            let codes = left.iter_mut().map(|id| {
                let code = *id % card;
                *id /= card;
                code as u32
            });
            out.push(codes.collect());
        }
        out.reverse();
        out
    }

    /// The combinations of the columns at `at` alone, each once.
    pub(super) fn part(&self, at: &[usize]) -> Option<ComboSet> {
        if at.iter().copied().eq(0..self.cards.len()) {
            return Some(ComboSet {
                cards: self.cards.clone(),
                ids: self.ids.clone(),
                found: OnceLock::new(),
            });
        }
        let columns = self.columns();
        let of: Vec<&[u32]> = at
            .iter()
            .filter_map(|i| columns.get(*i).map(Vec::as_slice))
            .collect();
        let cards = at.iter().filter_map(|i| self.cards.get(*i).copied()).collect();
        ComboSet::of(cards, &of)
    }

    fn found(&self) -> &Found {
        let all = || self.cards.iter().fold(1u64, |a, c| a.saturating_mul(*c));
        self.found.once(|| Found::of(all(), &self.ids))
    }

    /// Whether `combo`, a code for each column, is one of them.
    pub(super) fn holds(&self, combo: impl Iterator<Item = u32>) -> bool {
        let mut id = 0u64;
        for (code, card) in combo.zip(&self.cards) {
            let code = u64::from(code);
            if code >= *card {
                return false;
            }
            id = id.wrapping_mul(*card).wrapping_add(code);
        }
        self.found().holds(id)
    }

    /// [`ComboSet::rows`] by the loops that group rows, where there are few numbers and every code is read through
    /// a table at most: a row's number is its group.
    fn rows_of_groups(&self, n: usize, read: &[Read]) -> Option<Vec<bool>> {
        let every = self.cards.iter().try_fold(1u64, |a, c| a.checked_mul(*c))?;
        if every > FEW_BITS {
            return None;
        }
        let mut parts = Vec::with_capacity(read.len());
        for (r, card) in read.iter().zip(&self.cards) {
            let Read::Code(d, through) = r else {
                return None;
            };
            parts.push(scan::KeyPart {
                card: usize::try_from(*card).ok()?,
                ..match through {
                    Some(l) => l.part(d),
                    None => scan::KeyPart {
                        codes: d.codes.col(),
                        lut: None,
                        card: 0,
                    },
                }
            });
        }
        let key = scan::Key::new(parts)?;
        let mut allowed = vec![false; key.groups()];
        for id in &self.ids {
            if let Some(a) = allowed.get_mut(usize::try_from(*id).ok()?) {
                *a = true;
            }
        }
        scan::rows_of_groups(n, &key, &allowed, 1)
    }

    /// Which of `n` rows hold one of them, their codes read by `read`, and whether the blank row does
    /// (one more slot). `None`: a task failed.
    pub(super) fn rows(&self, n: usize, read: &[Read]) -> Option<Vec<bool>> {
        if read.len() != self.cards.len() {
            return None;
        }
        if let Some(mut out) = self.rows_of_groups(n, read) {
            out.push(self.holds(self.cards.iter().map(|_| 0)));
            return Some(out);
        }
        let found = self.found();
        let mut out = vec![false; n];
        let done = scan::pool::each(out.chunks_mut(CHUNK).collect(), |i, out: &mut [bool]| {
            let (mut unpacked, mut codes) = (Vec::new(), vec![0u32; BLOCK]);
            let mut ids = vec![0u64; BLOCK];
            for (j, out) in out.chunks_mut(BLOCK).enumerate() {
                let from = i.saturating_mul(CHUNK).saturating_add(j.saturating_mul(BLOCK));
                ids.fill(0);
                for (r, card) in read.iter().zip(&self.cards) {
                    match r {
                        Read::Code(d, through) => {
                            let col = d.codes.col();
                            let of = col.block(from, out.len(), &mut unpacked);
                            for (c, x) in codes.iter_mut().zip(of) {
                                *c = *x;
                            }
                            if let Some(l) = through {
                                l.grouped(codes.get_mut(..out.len()).unwrap_or_default());
                            }
                        }
                        Read::Led(d, rows) => {
                            let of = rows.get(from..).unwrap_or_default();
                            codes.fill(0);
                            for (c, row) in codes.iter_mut().zip(of) {
                                *c = d.codes.get(*row as usize).unwrap_or(0);
                            }
                        }
                    }
                    for (id, c) in ids.iter_mut().zip(&codes) {
                        *id = id.wrapping_mul(*card).wrapping_add(u64::from(*c));
                    }
                }
                for (o, id) in out.iter_mut().zip(&ids) {
                    *o = found.holds(*id);
                }
            }
        });
        out.push(self.holds(self.cards.iter().map(|_| 0)));
        done.then_some(out)
    }
}
