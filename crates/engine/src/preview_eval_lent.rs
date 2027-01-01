//! What the storage engine keeps from one query to the next, lent to the evaluations that run beside the one
//! that holds it (`preview_fork.rs`): they answer from it, and give back what they add.
//!
//! What is kept is shared, never copied: a [`Store`] lent holds the same scans, tables and codes, under keys
//! of its own. What a fork keeps is counted against the memory limit without what it was lent, which its lender
//! counts. Nothing is lent until a session has met two evaluations at once: one caller alone pays for none of
//! it.
//!
//! Role: cache aggregation (server)

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{FKind, Filter, Numbered, Shared, SharedKey, Store, entry_bytes};

/// How many things of each kind a store keeps, and their bytes: another one after it kept or dropped any.
pub(super) type Shape = [usize; 28];

/// What the main state lends now.
#[derive(Default)]
pub(in crate::preview) struct Lent(Mutex<Option<(Arc<Store>, Shape)>>);

impl Lent {
    fn lock(&self) -> MutexGuard<'_, Option<(Arc<Store>, Shape)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lends what `kept` holds from now on (`None`: nothing).
    pub(in crate::preview) fn lend(&self, kept: Option<&Store>) {
        let mut now = self.lock();
        let Some(kept) = kept else {
            *now = None;
            return;
        };
        let shape = kept.shape();
        if !now
            .as_ref()
            .is_some_and(|(s, was)| s.key == kept.key && *was == shape)
        {
            // (what was lent goes first: it may be the last to hold what was dropped since)
            *now = None;
            *now = Some((Arc::new(kept.sharing()), shape));
        }
    }

    /// Lends nothing any more: what the main state lets go must leave the memory.
    pub(in crate::preview) fn end(&self) {
        *self.lock() = None;
    }

    /// The store an evaluation beside the main state starts from, counting what it adds in `res`.
    pub(in crate::preview) fn borrow(&self, res: bicraft_mem::Reservation) -> Option<Store> {
        let lent = self.lock().as_ref().map(|(s, _)| Arc::clone(s))?;
        let mut own = lent.lent_beside(res);
        own.began = Some(own.shape());
        Some(own)
    }
}

/// Adds to `kept` what only `more` has.
fn fill<K: Eq + Hash, T>(kept: &mut HashMap<K, T>, more: HashMap<K, T>) {
    for (k, v) in more {
        kept.entry(k).or_insert(v);
    }
}

/// [`fill`] for things whose sizes are added up in `bytes`, those that fit under `most` together.
fn fill_within<K: Eq + Hash, T>(
    (kept, bytes): (&mut HashMap<K, T>, &mut usize),
    more: HashMap<K, T>,
    most: usize,
    size: impl Fn(&T) -> usize,
) {
    for (k, v) in more {
        let with = bytes.saturating_add(size(&v));
        if with <= most && !kept.contains_key(&k) {
            *bytes = with;
            kept.insert(k, v);
        }
    }
}

impl Store {
    fn shape(&self) -> Shape {
        [
            self.entries.values().len(),
            self.bytes,
            self.counted.len(),
            self.numbered.len(),
            self.numbered_bytes,
            self.listed.len(),
            self.listed_bytes,
            self.refused.len(),
            self.luts.len(),
            self.reach.len(),
            self.fusions.len(),
            self.fusion_bytes,
            self.conditions.len(),
            self.condition_bytes,
            self.all.len(),
            self.tables.len(),
            self.table_cells,
            self.values.len(),
            self.by_group.len(),
            self.by_group_bytes,
            self.iters.len(),
            self.folds.len(),
            self.ranks.len(),
            self.equal.len(),
            self.fans.len(),
            self.iterated.told(),
            self.known_rows,
            self.choices.values().filter(|c| c.clicked()).count(),
        ]
    }

    /// A store that holds what this one keeps for the next queries, counted nowhere. Of what tells how they are asked
    /// it has the slicers and the filters met: a page is read by several as by one.
    fn sharing(&self) -> Store {
        Store {
            key: self.key,
            entries: self.entries.clone(),
            counted: self.counted.clone(),
            numbered: self.numbered.clone(),
            told: self.told.clone(),
            numbered_bytes: self.numbered_bytes,
            listed: self.listed.clone(),
            listed_bytes: self.listed_bytes,
            refused: self.refused.clone(),
            bytes: self.bytes,
            luts: self.luts.clone(),
            reach: self.reach.clone(),
            fusions: self.fusions.clone(),
            fusion_bytes: self.fusion_bytes,
            conditions: self.conditions.clone(),
            wider: self.wider.clone(),
            condition_bytes: self.condition_bytes,
            all: self.all.clone(),
            tables: self.tables.clone(),
            table_cells: self.table_cells,
            values: self.values.clone(),
            by_group: self.by_group.clone(),
            by_group_bytes: self.by_group_bytes,
            iters: self.iters.clone(),
            folds: self.folds.clone(),
            ranks: self.ranks.clone(),
            equal: self.equal.clone(),
            fans: self.fans.sharing(),
            iterated: self.iterated.sharing(),
            shared: self.known_sets().collect(),
            known_rows: self.known_rows,
            asked: self.asked.clone(),
            slicers: self.slicers.clone(),
            choices: self.choices.clone(),
            cap: self.cap,
            ..Store::default()
        }
    }

    /// A store that starts from what this one keeps, and counts in `res` what it adds.
    pub(in crate::preview) fn lent_beside(&self, res: bicraft_mem::Reservation) -> Store {
        let mut own = self.sharing();
        own.lent = own.approx_bytes();
        own.res = res;
        own
    }

    /// The rows that filters are known to keep, the last ones read first.
    fn known_sets(&self) -> impl Iterator<Item = (SharedKey, Shared)> + '_ {
        self.shared.iter().filter_map(|(key, held)| match held {
            Shared::Known(k) => Some((key.clone(), Shared::Known(Arc::clone(k)))),
            Shared::Noted(_) => None,
        })
    }

    /// Tests: how many sets of rows it lends.
    #[cfg(test)]
    pub(in crate::preview) fn rows_known(&self) -> usize {
        self.known_sets().count()
    }

    /// An empty store for the same model and data, that counts what it keeps in `res`.
    pub(in crate::preview) fn like(&self, res: bicraft_mem::Reservation) -> Store {
        Store {
            key: self.key,
            cap: self.cap,
            res,
            ..Store::default()
        }
    }

    /// Whether it kept something since it was lent ([`Lent::borrow`]).
    pub(in crate::preview) fn has_more(&self) -> bool {
        self.began != Some(self.shape())
    }

    /// Takes from `other`, for the same model and data, what it does not hold, within its cap.
    pub(in crate::preview) fn take_from(&mut self, other: Store) {
        if self.key != other.key || self.private || other.private {
            return;
        }
        for (column, met) in other.choices {
            self.choices.entry(column).or_default().beside(&met);
        }
        for (column, met) in other.slicers {
            let mine = self.slicers.entry(column).or_insert(met);
            if *mine != met {
                *mine = None;
            }
        }
        // (what is numbered by combinations of its own is of use beside those very numbers alone)
        let most = self.cap() / 4;
        let combinations = (&mut self.numbered, &mut self.numbered_bytes);
        fill_within(combinations, other.numbered, most, |by| by.bytes());
        let numbers: HashSet<usize> = self
            .numbered
            .values()
            .map(|by| Arc::as_ptr(by) as usize)
            .collect();
        let numbered = |by: &Arc<Numbered>| numbers.contains(&(Arc::as_ptr(by) as usize));
        for (key, e) in other.entries.into_all() {
            if e.by.as_ref().is_none_or(numbered) && !self.entries.contains_key(&key) {
                let bytes = entry_bytes(&e);
                self.keep_entry(key, e, bytes);
            }
        }
        self.shrink_entries(self.room());
        // the rest is not made room for: only while there is some
        if self.approx_bytes() > self.cap() / 2 {
            return;
        }
        fill(&mut self.counted, other.counted);
        self.fans.take_from(other.fans, most);
        let most_iterated = self.most_iterated();
        self.iterated.take_from(other.iterated, most_iterated);
        for (key, held) in other.shared {
            // (those that an evaluation noted for the next one are known now)
            let held = match &held {
                Shared::Noted(found) => found
                    .set()
                    .map(|set| Shared::Known(Arc::new(super::KnownRows::new(set)))),
                Shared::Known(_) => Some(held),
            };
            if let Some(held) = held
                && !self
                    .shared
                    .iter()
                    .any(|(k, h)| *k == key && matches!(h, Shared::Known(_)))
            {
                self.shared.retain(|(k, _)| *k != key);
                self.shared.insert(0, (key, held));
                self.known_rows = self.known_rows.saturating_add(1);
            }
        }
        self.shared.truncate(super::MAX_SHARED_ROWS);
        self.refused.extend(other.refused);
        fill(&mut self.luts, other.luts);
        fill(&mut self.reach, other.reach);
        fill(&mut self.all, other.all);
        fill(&mut self.values, other.values);
        fill(&mut self.iters, other.iters);
        fill(&mut self.folds, other.folds);
        fill(&mut self.ranks, other.ranks);
        fill(&mut self.equal, other.equal);
        let fusions = (&mut self.fusions, &mut self.fusion_bytes);
        fill_within(fusions, other.fusions, most, |f| f.bytes());
        let tables = (&mut self.tables, &mut self.table_cells);
        fill_within(tables, other.tables, super::MAX_TABLE_CELLS, super::cells_of);
        let listed = (&mut self.listed, &mut self.listed_bytes);
        let told = other
            .listed
            .into_iter()
            .filter(|(_, l)| l.by().is_none_or(numbered));
        fill_within(listed, told.collect(), most, |l| l.bytes());
        if self.conditions.len() < super::MAX_CONDITIONS / 2 {
            let conditions = (&mut self.conditions, &mut self.condition_bytes);
            let codes = |f: &Filter| match &f.kind {
                FKind::Codes(kept) => kept.len(),
                _ => 0,
            };
            fill_within(conditions, other.conditions, most / 2, codes);
        }
        let by_group = (&mut self.by_group, &mut self.by_group_bytes);
        fill_within(by_group, other.by_group, super::MAX_BY_GROUP_BYTES, |d| {
            d.bits.len().saturating_mul(8)
        });
    }
}
