//! The grouped scans kept, found by their key and by what each could be folded for (G766).
//! Role: find aggregation (fast-path)
//!
//! A context whose aggregation is not kept looks for a kept scan of more columns to make it from
//! ([`Engine::fold_from_finer`](super::Engine), `preview_eval_refold.rs`). Iterators in one another
//! keep an entry for each of tens of thousands of contexts, and each looked at all of them. The scans that
//! have groups are filed by their aggregation, column, relationships and terms, then by their filters:
//! only those of the same filters, or of some of them, are looked at.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::{Agg, ColId, Entry, EntryKey, RelKey, linear};

/// The scans of one aggregation of a column that have groups, by their filters.
type ByBase = HashMap<Vec<u64>, Vec<Arc<EntryKey>>>;

/// The grouped scans kept.
#[derive(Default, Clone)]
pub(super) struct Entries {
    all: HashMap<Arc<EntryKey>, Arc<Entry>>,
    /// Those that have groups, by [`family`].
    grouped: HashMap<u64, ByBase>,
}

/// What two scans have in common when one may be folded into the other, but for their filters (two families
/// of one hash are told apart by who reads them).
fn family(agg: Agg, col: ColId, rels: &RelKey, terms: &[linear::TermKey]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (agg, col, rels, terms).hash(&mut h);
    h.finish()
}

impl Entries {
    pub(super) fn get(&self, key: &EntryKey) -> Option<&Arc<Entry>> {
        self.all.get(key)
    }

    pub(super) fn contains_key(&self, key: &EntryKey) -> bool {
        self.all.contains_key(key)
    }

    pub(super) fn values(&self) -> impl ExactSizeIterator<Item = &Arc<Entry>> {
        self.all.values()
    }

    /// Each scan and its key.
    pub(super) fn into_all(self) -> impl Iterator<Item = (Arc<EntryKey>, Arc<Entry>)> {
        self.all.into_iter()
    }

    pub(super) fn insert(&mut self, key: impl Into<Arc<EntryKey>>, e: Arc<Entry>) {
        let key = key.into();
        if self.all.insert(Arc::clone(&key), e).is_none() {
            self.file(key);
        }
    }

    fn file(&mut self, key: Arc<EntryKey>) {
        if !key.groups.is_empty() {
            let of = family(key.agg, key.col, &key.rels, &key.terms);
            let by_base = self.grouped.entry(of).or_default();
            by_base.entry(key.base.clone()).or_default().push(key);
        }
    }

    pub(super) fn retain(&mut self, mut stays: impl FnMut(&Entry) -> bool) {
        self.all.retain(|_, e| stays(e));
        self.grouped.clear();
        let left: Vec<Arc<EntryKey>> = self.all.keys().cloned().collect();
        left.into_iter().for_each(|k| self.file(k));
    }

    pub(super) fn clear(&mut self) {
        self.all.clear();
        self.grouped.clear();
    }

    /// The scans that have groups, of the state `agg` and everything else of `key` but its grouping.
    pub(super) fn beside(&self, agg: Agg, key: &EntryKey) -> impl Iterator<Item = (&EntryKey, &Arc<Entry>)> {
        let of = family(agg, key.col, &key.rels, &key.terms);
        let same = self.grouped.get(&of).and_then(|f| f.get(&key.base));
        self.of_keys(same.into_iter().flatten()).filter(move |(k, _)| {
            (k.agg, k.col) == (agg, key.col) && k.rels == key.rels && k.terms == key.terms
        })
    }

    /// The scans of `agg` over `col` that have groups and no terms, whose filters are some of `fps`.
    pub(super) fn under(
        &self,
        (agg, col): (Agg, ColId),
        rels: &RelKey,
        fps: &[u64],
    ) -> impl Iterator<Item = (&EntryKey, &Arc<Entry>)> {
        let mut keys: Vec<&Arc<EntryKey>> = Vec::new();
        if let Some(by_base) = self.grouped.get(&family(agg, col, rels, &[])) {
            let mut own = fps.to_vec();
            own.sort_unstable();
            own.dedup();
            // each choice of the filters looked up, unless there are fewer kept
            match u32::try_from(own.len()).ok().and_then(|n| 1usize.checked_shl(n)) {
                Some(choices) if choices <= by_base.len() => {
                    for choice in 0..choices {
                        let some = own.iter().enumerate();
                        let some = some.filter(|(i, _)| choice >> i & 1 == 1).map(|(_, f)| *f);
                        keys.extend(by_base.get(&some.collect::<Vec<u64>>()).into_iter().flatten());
                    }
                }
                _ => {
                    let within = |base: &[u64]| base.iter().all(|f| own.binary_search(f).is_ok());
                    let some = by_base.iter().filter(|(base, _)| within(base));
                    keys.extend(some.flat_map(|(_, k)| k));
                }
            }
        }
        #[cfg(test)]
        LOOKED.with(|n| n.set(n.get().saturating_add(keys.len())));
        self.of_keys(keys.into_iter())
            .filter(move |(k, _)| (k.agg, k.col) == (agg, col) && k.rels == *rels && k.terms.is_empty())
    }

    fn of_keys<'a>(
        &'a self,
        keys: impl Iterator<Item = &'a Arc<EntryKey>>,
    ) -> impl Iterator<Item = (&'a EntryKey, &'a Arc<Entry>)> {
        keys.filter_map(|k| Some((k.as_ref(), self.all.get(k)?)))
    }
}

#[cfg(test)]
thread_local! {
    /// Kept scans looked at by [`Entries::under`], for the tests.
    pub(super) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::super::Acc;
    use super::*;
    use crate::preview::general::V;

    fn key(groups: &[ColId], base: &[u64], terms: Vec<linear::TermKey>) -> EntryKey {
        EntryKey {
            agg: Agg::Sum,
            col: 1,
            groups: groups.to_vec(),
            base: base.to_vec(),
            rels: RelKey::default(),
            wanted: vec![0; groups.len()],
            terms,
        }
    }

    /// The scans that may serve a context are those whose filters are some of its own, found without looking
    /// at the thousands kept for other contexts (G766); one let go is no longer found.
    #[test]
    fn a_scan_to_fold_is_looked_for_among_those_of_its_filters() {
        let mut kept = Entries::default();
        let entry = || {
            Arc::new(Entry {
                cards: vec![2],
                by: None,
                acc: Acc::Value(V::Blank),
            })
        };
        for f in 0..5_000u64 {
            kept.insert(key(&[7], &[f], Vec::new()), entry());
            kept.insert(key(&[], &[f, f + 1], Vec::new()), entry());
        }
        kept.insert(key(&[7, 8], &[], Vec::new()), entry());
        kept.insert(key(&[8], &[3, 9], Vec::new()), entry());
        kept.insert(key(&[9], &[3], vec![(1, false, vec![2])]), entry());
        let under = |kept: &Entries, fps: &[u64]| {
            let rels = RelKey::default();
            let found = kept.under((Agg::Sum, 1), &rels, fps);
            let mut found: Vec<(Vec<ColId>, Vec<u64>)> =
                found.map(|(k, _)| (k.groups.clone(), k.base.clone())).collect();
            found.sort();
            found
        };
        let before = LOOKED.with(std::cell::Cell::get);
        let want = [
            (vec![7], vec![3]),
            (vec![7], vec![9]),
            (vec![7, 8], vec![]),
            (vec![8], vec![3, 9]),
        ];
        assert_eq!(under(&kept, &[9, 3, 9_999]), want);
        // (more filters than it is worth trying every choice of)
        let many: Vec<u64> = (10_000..10_040).chain([3, 9]).collect();
        assert_eq!(under(&kept, &many), want);
        let looked = LOOKED.with(std::cell::Cell::get) - before;
        assert!(looked < 100, "{looked} looked at");

        let beside = |kept: &Entries, k: &EntryKey| kept.beside(Agg::Sum, k).count();
        assert_eq!(beside(&kept, &key(&[7], &[3, 9], Vec::new())), 1);
        assert_eq!(beside(&kept, &key(&[], &[3], Vec::new())), 1);
        let mut left = 0;
        kept.retain(|_| {
            left += 1;
            left <= 10
        });
        let all: Vec<u64> = (0..5_001).collect();
        assert!(under(&kept, &all).len() <= 10);
        assert_eq!(kept.values().count(), 10);
    }
}
