//! Groupings of far more combinations than rows (`docs/dev/storage-engine.md`, "Groupings by the
//! combinations the rows hold").
//! Role: group column row (fast-path)
//!
//! A grouped scan has a group for every combination its columns could make, numbered from their
//! codes: 100,000 customers by 2,000 products are 200 million groups for a million sales, and
//! 100,000 customers by the 2,000 cities they live in as many, for 100,000 customers. Past what a
//! scan holds, or once most groups would be empty, the scan is keyed by numbers instead:
//!
//! - **Columns read through one column of the table** (the customer and the customer's city, by
//!   the customer's key) are one key, whose codes are the combinations that column's values
//!   make: known from its dictionary, without reading a row.
//! - **The combinations of keys** that the rows of the scan hold are listed
//!   ([`scan::Combined`]), and each row gets the number of its own. They follow the order of the
//!   first rows that hold them, and there are at most as many as rows.
//!
//! The groups hold the same rows either way, so every aggregation gives the same value.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use scan::Combined;

use super::fused::{hit, most_groups};
use super::{
    ColId, Combos, Engine, FCtx, Fail, Lut, MAX_ENTRY_BYTES, PredSet, RelKey, TabId, internal, rel_key, scan,
};
use crate::preview::limit;

/// Groups up to which a scan has one for every combination, whatever the rows.
const FEW_GROUPS: usize = limit(1 << 16, 64);

/// Groups per row of the table up to which a scan has one for every combination.
const GROUPS_PER_ROW: usize = 4;

/// Columns read through one column of the table are one key when that leaves this many times fewer groups, and
/// there would be more than so many, and one for this many rows (or as many as sums of doubles take another way
/// for): fewer cost little beside the rows, and what is read off a kept scan of every combination is not
/// off one of a merged key. The combinations are read off the column's dictionary.
const FEWER_GROUPS: usize = limit(8, 2);
const MANY_GROUPS: usize = limit(1 << 14, 8);
const ROWS_PER_GROUP: usize = 4;
const MANY_ORDERED: usize = limit(1 << 16, 1 << 12);

/// Rows from which it is asked whether a column tells another, and those there are for each of its values.
const TOLD_FROM: usize = limit(1 << 16, 16);
const ROWS_PER_TOLD: usize = 2;

/// The keys of a scan: each a grouping column (for the scan cache) and how the rows give its code.
pub(in crate::preview::general) type Keys = Vec<(ColId, Arc<Lut>)>;

/// The places of the grouping columns each key stands for, with the combinations of their codes when
/// it stands for several.
type Takes = Vec<(Vec<usize>, Option<Combined>)>;

/// The combinations of keys rows hold, by steps: how many more keys each reads.
type Steps = Vec<(usize, Arc<Combined>)>;

/// What a numbered grouping is kept under: the table, the grouping columns with the fingerprint of
/// how each is read, the filters and the relationships.
pub(super) type NumberedKey = (TabId, Vec<(ColId, u64)>, Vec<u64>, RelKey);

/// How the groups of a scan are numbered from the codes of its grouping columns (see the module's
/// notes).
#[derive(Debug)]
pub(in crate::preview::general) struct Numbered {
    /// The grouping columns each key stands for.
    takes: Takes,
    /// Codes of each key.
    cards: Vec<usize>,
    /// The combinations of keys the rows hold: each step is over the number the one before gives,
    /// then that many more keys (more than one when 64 bits do not number them all). Empty: a group
    /// for every combination of the keys.
    steps: Steps,
    /// Grouping columns.
    columns: usize,
}

/// What reading the codes of groups keeps from one to the next ([`Numbered::codes`]).
#[derive(Default)]
pub(in crate::preview::general) struct Work {
    keys: Vec<u32>,
    own: Vec<u32>,
}

impl Numbered {
    /// Whether a scan numbers only the combinations its rows hold; else there is a group for every one of the keys.
    pub(super) fn holds_met(&self) -> bool {
        !self.steps.is_empty()
    }

    /// Whether two numberings of the same grouping under the same filters give the same numbers: they are one, or both have a
    /// group for every combination of the keys, which is not kept.
    pub(super) fn alike(a: &Arc<Numbered>, b: &Arc<Numbered>) -> bool {
        let every = !a.holds_met() && !b.holds_met();
        Arc::ptr_eq(a, b) || every && a.columns == b.columns && a.cards == b.cards
    }

    /// Groups that are the combinations `held` of the codes of columns of `cards` codes.
    pub(super) fn of_combinations(held: Combined, cards: &[usize]) -> Numbered {
        Numbered {
            takes: (0..cards.len()).map(|i| (vec![i], None)).collect(),
            cards: cards.to_vec(),
            steps: vec![(cards.len(), Arc::new(held))],
            columns: cards.len(),
        }
    }

    /// The combinations of `parts` that the `kept` rows of `sel` hold, in as many steps as they need.
    /// `None`: a worker failed.
    pub(super) fn of_rows(
        sel: &scan::Selection<'_>,
        parts: &[scan::KeyPart<'_>],
        kept: usize,
    ) -> Result<Option<Numbered>, Fail> {
        let steps = in_steps(sel, parts, kept, || Ok(()))?;
        Ok(steps.map(|steps| Numbered {
            takes: (0..parts.len()).map(|i| (vec![i], None)).collect(),
            cards: parts.iter().map(|p| p.card).collect(),
            steps,
            columns: parts.len(),
        }))
    }

    /// The code of each column in group `g`, into `out`, for groups that are the combinations of the columns
    /// themselves ([`Numbered::of_rows`], [`Numbered::of_combinations`]).
    pub(super) fn codes_into(&self, g: usize, out: &mut [u32]) {
        if let [(_, held)] = self.steps.as_slice() {
            return held.codes_into(g, out);
        }
        let (mut id, mut end) = (g, out.len());
        for (take, held) in self.steps.iter().rev() {
            let start = end.saturating_sub(*take);
            let own = out.get_mut(start..end).unwrap_or_default();
            id = held.last_codes(id, own) as usize;
            end = start;
        }
    }

    /// The combinations a list of `len` holds, `columns` giving the codes of each of its columns and how
    /// many codes that column has, with the number of each: however many the columns could make.
    /// `None`: a worker failed.
    pub(in crate::preview::general) fn of_list(
        columns: &[(&[u32], usize)],
        len: usize,
    ) -> Result<Option<(Numbered, Vec<u32>)>, Fail> {
        let parts: Vec<scan::KeyPart<'_>> = columns
            .iter()
            .map(|(codes, card)| scan::KeyPart {
                codes: scan::Col::Plain(codes),
                lut: None,
                card: *card,
            })
            .collect();
        let Some(mut steps) = in_steps(&scan::Selection::all(len), &parts, len, || Ok(()))? else {
            return Ok(None);
        };
        let ids = match steps.pop() {
            Some((take, held)) => {
                let ids = held.ids().to_vec();
                steps.push((take, Arc::new(Arc::unwrap_or_clone(held).without_ids())));
                ids
            }
            None => Vec::new(),
        };
        let by = Numbered {
            takes: (0..columns.len()).map(|i| (vec![i], None)).collect(),
            cards: columns.iter().map(|(_, card)| *card).collect(),
            steps,
            columns: columns.len(),
        };
        Ok(Some((by, ids)))
    }

    /// The groups.
    pub(in crate::preview::general) fn groups(&self) -> usize {
        match self.steps.last() {
            Some((_, held)) => held.len(),
            None => product(&self.cards).unwrap_or(usize::MAX),
        }
    }

    /// The group of a combination of codes of the grouping columns, `code` giving that of each;
    /// `None`: no row holds it.
    pub(in crate::preview::general) fn group(&self, code: impl Fn(usize) -> Option<u32>) -> Option<usize> {
        let key = |k: usize| -> Option<u32> {
            let (at, held) = self.takes.get(k)?;
            match held {
                None => code(*at.first()?),
                Some(h) => {
                    let codes = at.iter().map(|i| code(*i).unwrap_or(u32::MAX));
                    u32::try_from(h.id(codes)?).ok()
                }
            }
        };
        if self.steps.is_empty() {
            let mut g = 0usize;
            for (k, card) in self.cards.iter().enumerate() {
                let c = key(k)? as usize;
                if c >= (*card).max(1) {
                    return None;
                }
                g = g.checked_mul((*card).max(1))?.checked_add(c)?;
            }
            return Some(g);
        }
        let mut next = 0usize;
        let mut so_far = None;
        for (take, held) in &self.steps {
            let keys = (next..next.saturating_add(*take)).map(|k| key(k).unwrap_or(u32::MAX));
            let id = held.id(so_far.into_iter().chain(keys))?;
            so_far = Some(u32::try_from(id).ok()?);
            next = next.saturating_add(*take);
        }
        so_far.map(|g| g as usize)
    }

    /// The code of each grouping column in group `g`, into `out` (`w`: kept from one group to the
    /// next).
    pub(in crate::preview::general) fn codes(&self, g: usize, w: &mut Work, out: &mut [u32]) {
        let Work { keys, own } = w;
        keys.clear();
        keys.resize(self.cards.len(), 0);
        if self.steps.is_empty() {
            super::iterx::decode(&self.cards, g, keys);
        }
        let (mut id, mut end) = (g, self.cards.len());
        for (take, held) in self.steps.iter().rev() {
            held.codes(id, own);
            let start = end.saturating_sub(*take);
            // (after the number the step before gives)
            let more = own.iter().skip(own.len().saturating_sub(*take));
            for (slot, c) in keys.iter_mut().skip(start).zip(more) {
                *slot = *c;
            }
            id = own.first().map_or(0, |c| *c as usize);
            end = start;
        }
        for ((at, held), key) in self.takes.iter().zip(keys.iter()) {
            match held {
                None => {
                    if let Some(slot) = at.first().and_then(|i| out.get_mut(*i)) {
                        *slot = *key;
                    }
                }
                Some(h) => {
                    h.codes(*key as usize, own);
                    for (i, c) in at.iter().zip(own.iter()) {
                        if let Some(slot) = out.get_mut(*i) {
                            *slot = *c;
                        }
                    }
                }
            }
        }
    }

    /// The rows of each group, where they were counted as the groups were told apart.
    pub(super) fn counts(&self) -> Option<&[u32]> {
        self.steps.last().and_then(|(_, held)| held.counts())
    }

    /// Whether its groups are the combinations of the columns themselves, in their order.
    fn of_columns(&self) -> bool {
        let own = |(k, (at, held)): (usize, &(Vec<usize>, Option<Combined>))| held.is_none() && *at == [k];
        self.holds_met() && self.takes.iter().enumerate().all(own)
    }

    /// Grouping columns.
    pub(in crate::preview::general) fn columns(&self) -> usize {
        self.columns
    }

    /// Bytes it holds.
    pub(super) fn bytes(&self) -> usize {
        let keys: usize = self
            .takes
            .iter()
            .filter_map(|(_, h)| h.as_ref())
            .map(Combined::bytes)
            .sum();
        let steps: usize = self.steps.iter().map(|(_, h)| h.bytes()).sum();
        keys.saturating_add(steps)
    }
}

/// The combinations of columns of `cards` codes.
pub(in crate::preview::general) fn product(cards: &[usize]) -> Option<usize> {
    cards.iter().try_fold(1usize, |a, c| a.checked_mul((*c).max(1)))
}

/// Whether a scan of `rows` rows has a group for every combination of its keys, `groups` of them
/// (`None`: more than can be counted) of `bytes` each.
pub(super) fn every(groups: Option<usize>, bytes: usize, rows: usize) -> bool {
    groups.is_some_and(|g| (g <= FEW_GROUPS || g <= rows.saturating_mul(GROUPS_PER_ROW)) && holds(g, bytes))
}

/// Whether a group for every combination takes more room than numbering the `rows` rows by those they
/// hold: worth counting the rows left first.
pub(super) fn roomy(groups: Option<usize>, bytes: usize, rows: usize) -> bool {
    groups.is_some_and(|g| g > FEW_GROUPS && g.saturating_mul(bytes) > rows.saturating_mul(8))
}

/// Whether a scan can hold `groups` groups of `bytes` each.
pub(super) fn holds(groups: usize, bytes: usize) -> bool {
    groups <= most_groups() && groups.saturating_mul(bytes) <= MAX_ENTRY_BYTES
}

impl Engine<'_, '_> {
    /// Every group `by` numbers, in the order of the first rows that hold them among those `p` selects of `n`, with the numbers.
    pub(in crate::preview::general) fn combos_numbered(
        &mut self,
        by: &Arc<Numbered>,
        (n, p): (usize, Option<&PredSet>),
    ) -> Result<Combos, Fail> {
        // (the numbers follow the first rows, or the codes)
        let mut order = None;
        if let Some((_, held)) = by.steps.last().filter(|(_, held)| held.by_codes()) {
            let groups = held.len();
            let _rows = self.charge_bytes(
                &move || format!("the first rows of {groups} combinations"),
                groups.saturating_mul(12),
            )?;
            self.tick_scan(n)?;
            let all = PredSet::all(n);
            let Some(first) = held.first_rows(&p.unwrap_or(&all).selection()) else {
                return internal();
            };
            order = Some(first.into_iter().map(|(_, g)| g).collect::<Vec<u32>>());
        }
        let (count, width) = (order.as_ref().map_or(by.groups(), Vec::len), by.columns());
        let charge = self.charge_bytes(
            &|| format!("the {count} combinations of {width} grouping columns"),
            Combos::bytes_for(width.saturating_add(1), count),
        )?;
        let own = by.of_columns();
        let group = |at: usize| match &order {
            Some(order) => order.get(at).map_or(usize::MAX, |g| *g as usize),
            None => at,
        };
        let mut out = Combos::filled(width, count, |at, codes| match own {
            true => by.codes_into(group(at), codes),
            false => by.codes(group(at), &mut Work::default(), codes),
        })
        .charged(charge);
        let every =
            order.unwrap_or_else(|| scan::pool::table(count, |g| u32::try_from(g).unwrap_or(u32::MAX)));
        out.numbers = Some((Arc::clone(by), Arc::new(every)));
        Ok(out)
    }

    /// What the numbers of a scan of `t` under `base` grouped by `keys` are kept under.
    fn numbered_key(
        &mut self,
        t: TabId,
        base: &FCtx,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<NumberedKey, Fail> {
        let mut fps = Vec::with_capacity(base.filters.len());
        for f in &base.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let read = keys.iter().zip(self.wanted_fps(keys));
        let of = read.map(|((g, _), fp)| (*g, fp)).collect();
        Ok((t, of, fps, rel_key(base)))
    }

    /// Whether the combinations of `keys` that the rows of `t` hold under `base` are numbered already:
    /// a scan by their numbers has fewer groups than one of every combination, `groups` of them.
    pub(super) fn numbers_known(
        &mut self,
        t: TabId,
        base: &FCtx,
        keys: &[(ColId, Arc<Lut>)],
        groups: Option<usize>,
    ) -> Result<bool, Fail> {
        if groups.is_some_and(|g| g <= FEW_GROUPS) || self.store_mut()?.numbered.is_empty() {
            return Ok(false);
        }
        let key = self.numbered_key(t, base, keys)?;
        Ok(self.store_mut()?.numbered.contains_key(&key))
    }

    /// The keys of a scan of the `n` rows of `t`, those `p` selects (the filters `base`), grouped by
    /// `keys`, and how they number the groups, `bytes` each; `None`: a group for every combination
    /// of `keys` (`each`: never, but when they cannot be numbered).
    pub(in crate::preview::general) fn numbered(
        &mut self,
        (t, n): (TabId, usize),
        base: &FCtx,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
        (bytes, each): (usize, bool),
    ) -> Result<Option<(Keys, Arc<Numbered>)>, Fail> {
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        let whole = !each && every(product(&cards), bytes, n);
        if keys.is_empty() || whole && !self.classes_share(keys)? && !self.fewer_as_one(keys, n)? {
            return Ok(None);
        }
        if !each && let Some(made) = self.told_alone((t, n), base, p, keys)? {
            return Ok(Some(made));
        }
        let told = self.told_keys((n, p), keys)?;
        let (mut own, takes) = self.one_key_each(base, p, told.as_deref().unwrap_or(keys))?;
        let own_cards: Vec<usize> = own.iter().map(|(_, l)| l.card).collect();
        if !each && every(product(&own_cards), bytes, n) {
            let by = Numbered {
                takes,
                cards: own_cards,
                steps: Vec::new(),
                columns: keys.len(),
            };
            hit();
            return Ok(Some((own, Arc::new(by))));
        }
        let key = self.numbered_key(t, base, keys)?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&key.1, &key.2).hash(&mut h);
        let fp = h.finish() | 1;
        let first = keys.first().map(|(g, _)| *g).unwrap_or_default();
        let by = match self.store_mut()?.numbered.get(&key) {
            Some(by) => Arc::clone(by),
            None => {
                let Some(steps) = self.steps(n, p, &own)? else {
                    return Ok(None);
                };
                let by = Arc::new(Numbered {
                    takes,
                    cards: own_cards,
                    steps,
                    columns: keys.len(),
                });
                let held = by.bytes();
                if !self.keep_soft_result(&|| "the combinations a grouping's rows hold".into(), held) {
                    return Ok(None);
                }
                self.store_mut()?.keep_numbered(key, Arc::clone(&by), held);
                by
            }
        };
        let Some((_, ids)) = by.steps.last() else {
            return internal();
        };
        let l = own.first().map(|(_, l)| l.col).unwrap_or_default();
        own = vec![(
            first,
            Arc::new(Lut {
                col: l,
                map: None,
                card: ids.len(),
                ids: Some(Arc::clone(ids)),
                fp,
                one_each: Default::default(),
            }),
        )];
        hit();
        Ok(Some((own, by)))
    }

    /// Whether `keys` make far fewer groups over `rows` rows when those read through one column of the table are one key: at
    /// most a group for each of that column's codes.
    pub(super) fn fewer_as_one(&mut self, keys: &[(ColId, Arc<Lut>)], rows: usize) -> Result<bool, Fail> {
        let cards = keys.iter().map(|(_, l)| l.card.max(1));
        let groups = cards.fold(1usize, usize::saturating_mul);
        let many = (rows / ROWS_PER_GROUP).clamp(MANY_GROUPS, MANY_ORDERED);
        if groups < many {
            return Ok(false);
        }
        Ok(self
            .groups_as_one(keys)?
            .is_some_and(|fewer| fewer <= groups / FEWER_GROUPS))
    }

    /// The most groups `keys` make when those read through one column of the table are one key; `None`: no
    /// two are.
    pub(super) fn groups_as_one(&mut self, keys: &[(ColId, Arc<Lut>)]) -> Result<Option<usize>, Fail> {
        // each column read, and the combinations of the keys read through it
        let mut columns: Vec<(ColId, usize)> = Vec::new();
        for (_, l) in keys {
            match columns.iter_mut().find(|(c, _)| *c == l.col && l.ids.is_none()) {
                Some((_, n)) => *n = n.saturating_mul(l.card.max(1)),
                None => columns.push((l.col, l.card.max(1))),
            }
        }
        if columns.len() == keys.len() {
            return Ok(None);
        }
        let mut groups = 1usize;
        for (c, n) in columns {
            groups = groups.saturating_mul(n.min(self.col(c)?.values.len().max(1)));
        }
        Ok(Some(groups))
    }

    /// The combinations of `cols`, columns of `t` that no filter reaches in `fc`, when one of them tells the others:
    /// its values, in the order of their first rows, each with what it tells.
    pub(super) fn combos_told(
        &mut self,
        fc: &FCtx,
        t: TabId,
        cols: &[ColId],
    ) -> Result<Option<Combos>, Fail> {
        let rows = self.rows(t)?;
        let mut most = (0usize, 0usize);
        for (at, c) in cols.iter().enumerate() {
            most = most.max((self.col(*c)?.values.len(), at));
        }
        let Some(by) = cols.get(most.1).copied() else {
            return Ok(None);
        };
        if cols.len() < 2 || rows < TOLD_FROM || most.0 > rows / ROWS_PER_TOLD {
            return Ok(None);
        }
        let mut told = Vec::with_capacity(cols.len());
        for c in cols {
            told.push(match *c == by {
                true => None,
                false => match self.codes_told(by, *c)? {
                    None => return Ok(None),
                    codes => codes,
                },
            });
        }
        let Some(list) = self.combos_storage(fc, t, &[by])? else {
            return Ok(None);
        };
        let d = self.col(by)?;
        let blank = self.has_blank_code(&d)?;
        // (a blank beside something is not the row of blanks a table has for the keys it lacks)
        let of = |code: u32, told: &Option<Arc<Vec<u32>>>| match told {
            _ if code == 0 && !blank => 0,
            None => code,
            Some(codes) => codes.get(code as usize).copied().unwrap_or(0),
        };
        let more = blank && told.iter().any(|t| of(0, t) != 0) && self.has_blank_row(t)?;
        let count = list.len();
        let width = cols.len();
        let held = self.charge_bytes(
            &move || format!("the {count} combinations of {width} grouping columns"),
            Combos::bytes_for(width, count),
        )?;
        self.tick(count)?;
        let codes_of = &list.codes;
        let mut out = Combos::filled(width, count, |at, codes| {
            let code = codes_of.get(at).copied().unwrap_or(0);
            codes
                .iter_mut()
                .zip(&told)
                .for_each(|(slot, t)| *slot = of(code, t));
        })
        .charged(held);
        if more {
            out.push(&[]);
        }
        #[cfg(test)]
        crate::preview::facts::TOLD.with(|t| t.set(t.get().saturating_add(1)));
        Ok(Some(out))
    }

    /// The one key that `keys` are over every row of `t` when one of their columns tells the others, its groups those of
    /// that column's values: each has a row, so they are the combinations that the rows hold, and no row is read for
    /// them. `None`: it is not so.
    pub(in crate::preview::general) fn told_alone(
        &mut self,
        (t, n): (TabId, usize),
        base: &FCtx,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<(Keys, Arc<Numbered>)>, Fail> {
        if p.is_some() || keys.len() < 2 || self.wanted_fps(keys).iter().any(|w| *w != 0) {
            return Ok(None);
        }
        let key = self.numbered_key(t, base, keys)?;
        if let Some((own, by)) = self.store_mut()?.told.get(&key) {
            return Ok(Some((own.clone(), Arc::clone(by))));
        }
        let Some(told) = self.told_keys((n, None), keys)? else {
            return Ok(None);
        };
        let Some((first, by)) = told.first().map(|(g, l)| (*g, l.col)) else {
            return Ok(None);
        };
        if told.iter().any(|(_, l)| l.col != by) {
            return Ok(None);
        }
        // (a value no row has is a blank that the rows hold as the first one)
        let d = self.col(by)?;
        let codes = d.values.len();
        let mut held = vec![true; codes];
        let blank = self.has_blank_code(&d)?;
        for code in d.blank_codes() {
            if let Some(h) = held.get_mut(code) {
                *h = code == 0 && blank;
            }
        }
        self.tick(codes)?;
        let mut left = scan::Selection::all(codes);
        left.masks = vec![&held];
        let own: Vec<u32> = (0..u32::try_from(codes).unwrap_or(u32::MAX)).collect();
        let parts = told.iter().map(|(_, l)| scan::KeyPart {
            codes: scan::Col::Plain(l.map.as_deref().unwrap_or(&own)),
            lut: None,
            card: l.card,
        });
        let parts: Vec<scan::KeyPart<'_>> = parts.collect();
        let Some(made) = Combined::of(&left, &parts) else {
            return Ok(None);
        };
        let mut fp = std::collections::hash_map::DefaultHasher::new();
        (&key.1, by, "told").hash(&mut fp);
        let lut = Lut {
            col: by,
            map: Some(made.ids().to_vec().into()),
            card: made.len(),
            ids: None,
            fp: fp.finish() | 1,
            one_each: Default::default(),
        };
        let numbered = Arc::new(Numbered {
            cards: vec![made.len()],
            takes: vec![((0..keys.len()).collect(), Some(made.without_ids()))],
            steps: Vec::new(),
            columns: keys.len(),
        });
        let bytes = numbered.bytes().saturating_add(codes.saturating_mul(4));
        if !self.keep_soft_result(&|| "the combinations a column tells".into(), bytes) {
            return Ok(None);
        }
        let own: Keys = vec![(first, Arc::new(lut))];
        self.store_mut()?
            .keep_told(key, (own.clone(), Arc::clone(&numbered)), bytes);
        hit();
        Ok(Some((own, numbered)))
    }

    /// `keys` with those read through columns that another of them tells read through that one: the name of a
    /// customer beside its id in the same table of `rows` rows. `None`: there is none.
    fn told_keys(
        &mut self,
        (rows, p): (usize, Option<&PredSet>),
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Keys>, Fail> {
        let mut read: Vec<(usize, ColId)> = Vec::new();
        for (_, l) in keys {
            if l.ids.is_some() {
                return Ok(None);
            }
            if !read.iter().any(|(_, c)| *c == l.col) {
                read.push((self.col(l.col)?.values.len(), l.col));
            }
        }
        // (the one of most values may tell the others; one with a value for nearly each row tells them all, and
        // saves nothing)
        let Some((most, by)) = read.iter().copied().reduce(|a, b| if b.0 > a.0 { b } else { a }) else {
            return Ok(None);
        };
        if read.len() < 2 || rows < TOLD_FROM || most > rows / ROWS_PER_TOLD {
            return Ok(None);
        }
        let mut own = keys.to_vec();
        let mut any = false;
        for (_, c) in read.into_iter().filter(|(_, c)| *c != by) {
            let Some(codes) = self.codes_told(by, c)? else {
                continue;
            };
            // (few rows left by the filters are numbered sooner than the values)
            if !any && p.is_some() && self.selected(rows, p)? < most.saturating_mul(ROWS_PER_TOLD) {
                return Ok(None);
            }
            any = true;
            for (_, l) in own.iter_mut().filter(|(_, l)| l.col == c) {
                let map: Vec<u32> = match l.map.as_deref() {
                    None => codes.to_vec(),
                    Some(m) => (codes.iter())
                        .map(|x| m.get(*x as usize).copied().unwrap_or(0))
                        .collect(),
                };
                *l = Arc::new(Lut {
                    col: by,
                    map: Some(map.into()),
                    card: l.card,
                    ids: None,
                    fp: l.fp,
                    one_each: Default::default(),
                });
            }
        }
        #[cfg(test)]
        crate::preview::facts::TOLD.with(|t| t.set(t.get().saturating_add(usize::from(any))));
        Ok(any.then_some(own))
    }

    /// `keys` with those read through one column of the table as one, and the places in `keys` each
    /// stands for. Of that column, only the codes that `p` (the filters `base`) leaves are combined.
    fn one_key_each(
        &mut self,
        base: &FCtx,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<(Keys, Takes), Fail> {
        let fps = self.wanted_fps(keys);
        let mut own: Keys = Vec::new();
        let mut takes = Takes::new();
        let mut places: Vec<Vec<usize>> = Vec::new();
        for (i, (_, l)) in keys.iter().enumerate() {
            let same = |at: &&mut Vec<usize>| {
                let k = at.first().and_then(|j| keys.get(*j));
                l.ids.is_none() && k.is_some_and(|(_, k)| k.col == l.col && k.ids.is_none())
            };
            match places.iter_mut().find(same) {
                Some(at) => at.push(i),
                None => places.push(vec![i]),
            }
        }
        for at in places {
            let of: Vec<&(ColId, Arc<Lut>)> = at.iter().filter_map(|i| keys.get(*i)).collect();
            let Some((g, l)) = of.first() else {
                continue;
            };
            let mut held = None;
            // (the numbers are those of the codes left: another filter's are others)
            let mut left_by: Vec<u64> = Vec::new();
            if of.len() > 1 {
                let read = self.col(l.col)?;
                let codes = read.values.len();
                self.tick(codes)?;
                let mut left = scan::Selection::all(codes);
                left.masks = p.map_or_else(Vec::new, |p| p.allowed_of(&read));
                if !left.masks.is_empty() {
                    for f in &base.filters {
                        left_by.push(self.filter_fp(f)?);
                    }
                    left_by.sort_unstable();
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    rel_key(base).hash(&mut h);
                    left_by.push(h.finish());
                }
                let own: Vec<u32> = (0..u32::try_from(codes).unwrap_or(u32::MAX)).collect();
                let parts: Vec<scan::KeyPart<'_>> = of
                    .iter()
                    .map(|(_, l)| scan::KeyPart {
                        codes: scan::Col::Plain(l.map.as_deref().unwrap_or(&own)),
                        lut: None,
                        card: l.card,
                    })
                    .collect();
                held = Combined::of(&left, &parts);
                #[cfg(test)]
                if !left.masks.is_empty() {
                    AS_ONE.with(|n| n.set(n.get().max(held.as_ref().map_or(0, Combined::len))));
                }
            }
            match held {
                Some(h) => {
                    let mut fp = std::collections::hash_map::DefaultHasher::new();
                    at.iter()
                        .filter_map(|i| Some((keys.get(*i)?.0, fps.get(*i)?)))
                        .for_each(|of| of.hash(&mut fp));
                    left_by.hash(&mut fp);
                    own.push((
                        *g,
                        Arc::new(Lut {
                            col: l.col,
                            map: Some(h.ids().to_vec().into()),
                            card: h.len(),
                            ids: None,
                            fp: fp.finish() | 1,
                            one_each: Default::default(),
                        }),
                    ));
                    takes.push((at, Some(h.without_ids())));
                }
                None => {
                    for (i, k) in at.iter().zip(&of) {
                        own.push((*k).clone());
                        takes.push((vec![*i], None));
                    }
                }
            }
        }
        Ok((own, takes))
    }

    /// How many of `n` rows `p` selects.
    pub(in crate::preview::general) fn selected(
        &mut self,
        n: usize,
        p: Option<&PredSet>,
    ) -> Result<usize, Fail> {
        let Some(p) = p else {
            return Ok(n);
        };
        self.count_left(&p.selection())
    }

    /// How many rows `sel` selects.
    pub(in crate::preview::general) fn count_left(
        &mut self,
        sel: &scan::Selection<'_>,
    ) -> Result<usize, Fail> {
        let n = sel.rows;
        self.tick_scan(n)?;
        let threads = scan::threads_for(n, 0);
        let one = || scan::Counts::new(1);
        match scan::scan(sel, &scan::Key::single(), None, threads, one) {
            Some(c) => Ok(c.0.first().map_or(0, |k| usize::try_from(*k).unwrap_or(n))),
            None => internal(),
        }
    }

    /// Whether the first of the `n` rows, among those `p` selects, hold more than `most`
    /// combinations of `keys` already: all of them do then.
    pub(in crate::preview::general) fn more_than(
        &mut self,
        n: usize,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
        most: usize,
    ) -> Result<bool, Fail> {
        let read = most.saturating_mul(4);
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        if read >= n || !Combined::fits(&cards) {
            return Ok(false);
        }
        self.tick_scan(read)?;
        let what = move || format!("the combinations {read} rows hold");
        let _held = self.charge_bytes(&what, Combined::bytes_for(read, read))?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let parts: Vec<scan::KeyPart<'_>> = keys.iter().zip(&datas).map(|((_, l), d)| l.part(d)).collect();
        let all = PredSet::all(n);
        let mut first = p.unwrap_or(&all).selection();
        first.rows = read;
        Ok(Combined::of(&first, &parts).is_some_and(|c| c.len() > most))
    }

    /// How many combinations of `keys` the rows `p` selects among the first `read` of `n` hold; `None`: they are not numbered at once.
    pub(in crate::preview::general) fn combinations_among(
        &mut self,
        read: usize,
        n: usize,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<usize>, Fail> {
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        if !Combined::fits(&cards) {
            return Ok(None);
        }
        self.tick_scan(read)?;
        let what = move || format!("the combinations {read} rows hold");
        let _held = self.charge_bytes(&what, Combined::bytes_for(read, read))?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let parts: Vec<scan::KeyPart<'_>> = keys.iter().zip(&datas).map(|((_, l), d)| l.part(d)).collect();
        let every = PredSet::all(n);
        let mut first = p.unwrap_or(&every).selection();
        first.rows = read;
        Ok(Combined::of(&first, &parts).map(|c| c.len()))
    }

    /// The combinations of `keys` that the rows `p` selects hold ([`Numbered::steps`]); `None`: the
    /// query's memory does not hold them.
    fn steps(
        &mut self,
        n: usize,
        p: Option<&PredSet>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Steps>, Fail> {
        let all = PredSet::all(n);
        let sel = p.unwrap_or(&all).selection();
        let kept = self.selected(n, p)?;
        let refused = self.mem.refused;
        let what = move || format!("the combinations {kept} rows hold");
        let Ok(_held) = self.charge_bytes(&what, Combined::bytes_for(n, kept)) else {
            self.mem.refused = refused;
            self.mem.left_out = self.mem.left_out.saturating_add(1);
            return Ok(None);
        };
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let parts: Vec<scan::KeyPart<'_>> = keys.iter().zip(&datas).map(|((_, l), d)| l.part(d)).collect();
        in_steps(&sel, &parts, kept, || {
            self.tick_scan(n)?;
            self.trace_scanned(n);
            Ok(())
        })
    }
}

/// The combinations of `parts` that the `kept` rows of `sel` hold, in as many steps as 64 bits need to
/// number them all, each a reading of the rows (`read`, called before it). `None`: a worker failed, or
/// there is nothing to number.
fn in_steps(
    sel: &scan::Selection<'_>,
    parts: &[scan::KeyPart<'_>],
    kept: usize,
    mut read: impl FnMut() -> Result<(), Fail>,
) -> Result<Option<Steps>, Fail> {
    let mut out = Steps::new();
    // the last step, whose numbers the next one reads
    let mut last: Option<(usize, Combined)> = None;
    let mut at = 0usize;
    while at < parts.len() {
        read()?;
        let mut of: Vec<scan::KeyPart<'_>> = Vec::new();
        if let Some((_, h)) = &last {
            of.push(scan::KeyPart {
                codes: scan::Col::Plain(h.ids()),
                lut: None,
                card: h.len(),
            });
        }
        let mut cards: Vec<usize> = of.iter().map(|p| p.card).collect();
        let from = at;
        while let Some(k) = parts.get(at) {
            cards.push(k.card);
            if !Combined::fits(&cards) {
                break;
            }
            of.push(*k);
            at = at.saturating_add(1);
        }
        let Some(held) = Combined::numbered(sel, &of, kept).filter(|_| at > from) else {
            return Ok(None);
        };
        if let Some((take, h)) = last.replace((at.saturating_sub(from), held)) {
            out.push((take, Arc::new(h.without_ids())));
        }
    }
    out.extend(last.map(|(take, h)| (take, Arc::new(h))));
    Ok((!out.is_empty()).then_some(out))
}

#[cfg(test)]
thread_local! {
    /// The most combinations made one key under a filter on this thread.
    pub(in crate::preview) static AS_ONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
