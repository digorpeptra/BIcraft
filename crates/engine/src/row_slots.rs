//! Rows found again by what some of their cells hold, in four to eight bytes a row: a table of row
//! numbers placed by a hash, whose caller compares the rows themselves. What a map keyed by the
//! cells would hold (their texts, a vector per row) stays in the rows (G165).
//! Role: index row

use std::hash::{BuildHasher, Hash, RandomState};

/// No row.
const NONE: u32 = u32::MAX;

/// Row numbers, each found by the key of its row.
#[derive(Debug, Clone, Default)]
pub(crate) struct Slots {
    /// A power of two of them, half empty at least; none before the first row.
    slots: Vec<u32>,
    len: usize,
    hasher: RandomState,
}

impl Slots {
    /// The slot of the row whose key is `key`, else the empty one it would take; `key_of` gives
    /// the key of a row held.
    fn at<K: Hash + Eq>(&self, key: &K, key_of: impl Fn(u32) -> K) -> Option<usize> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut i = usize::try_from(self.hasher.hash_one(key) & u64::try_from(mask).ok()?).ok()?;
        // (an empty slot ends the search: half of them are)
        for _ in 0..self.slots.len() {
            let n = *self.slots.get(i)?;
            if n == NONE || key_of(n) == *key {
                return Some(i);
            }
            i = i.wrapping_add(1) & mask;
        }
        None
    }

    /// The row whose key is `key`.
    pub(crate) fn find<K: Hash + Eq>(&self, key: &K, key_of: impl Fn(u32) -> K) -> Option<u32> {
        let i = self.at(key, key_of)?;
        self.slots.get(i).copied().filter(|n| *n != NONE)
    }

    /// The row whose key is `key`, else row `n`, held from now on.
    pub(crate) fn find_or_add<K: Hash + Eq>(&mut self, key: &K, n: u32, key_of: impl Fn(u32) -> K) -> u32 {
        if self.len.saturating_mul(2) >= self.slots.len() {
            let size = self.slots.len().saturating_mul(2).max(16);
            let old = std::mem::replace(&mut self.slots, vec![NONE; size]);
            for row in old.into_iter().filter(|r| *r != NONE) {
                if let Some(i) = self.at(&key_of(row), &key_of)
                    && let Some(s) = self.slots.get_mut(i)
                {
                    *s = row;
                }
            }
        }
        let Some(slot) = self.at(key, key_of).and_then(|i| self.slots.get_mut(i)) else {
            return n;
        };
        if *slot == NONE {
            *slot = n;
            self.len = self.len.saturating_add(1);
        }
        *slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text that shares its hash with every text of its length.
    #[derive(PartialEq, Eq)]
    struct Alike<'a>(&'a str);

    impl Hash for Alike<'_> {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            self.0.len().hash(state);
        }
    }

    #[test]
    fn rows_are_found_again_among_those_of_the_same_hash() {
        let words: Vec<String> = (0..500).map(|i| format!("w{}", i % 170)).collect();
        let key_of = |n: u32| Alike(&words[n as usize]);
        let mut slots = Slots::default();
        assert_eq!(slots.find(&Alike("w1"), key_of), None);
        for i in 0..500u32 {
            let got = slots.find_or_add(&key_of(i), i, key_of);
            assert_eq!(got, i % 170, "the first row of the same word");
        }
        for i in 0..500u32 {
            assert_eq!(slots.find(&key_of(i), key_of), Some(i % 170));
        }
        assert_eq!(slots.find(&Alike("w170"), key_of), None);
    }
}
