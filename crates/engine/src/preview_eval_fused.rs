//! Grouping columns that together have more combinations than one scan can number, although few of
//! them exist: the country, region and town of 23,000 places, or the number and title of 700,000
//! pictures. The columns that depend on one column of the scanned table (its foreign key to their
//! table, or its own key) are numbered as one, by the combinations its values lead to
//! (`docs/dev/column-store.md`, "Combinations that rows hold").
//! Role: group table row (fast-path)

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::sync::Arc;

use bicraft_scan as scan;

use super::super::Mix;
use super::{ColId, Engine, FCtx, Fail, Lut, RelKey, TabId, rel_key};

/// What a grouping's numbers are kept under: the scanned table, the columns, the relationships changed,
/// and the key every column is read through (`None`: each through its own).
pub(super) type FusionKey = (TabId, Vec<ColId>, RelKey, Option<ColId>);

/// Two codes → the number of their pair.
type Pairs = HashMap<u64, u32, BuildHasherDefault<Mix>>;

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

/// Grouping columns numbered as one.
struct Part {
    /// Their positions among the columns given, in the order they are paired.
    members: Vec<usize>,
    /// The number of a combination of the columns so far with the code of each next one.
    pairs: Vec<Pairs>,
    /// Numbers.
    card: usize,
}

/// A grouping whose columns are numbered together where they depend on one column.
pub(super) struct Fusion {
    parts: Vec<Part>,
    /// The grouping columns of the scan, one per part.
    pub(super) keys: Vec<(ColId, Arc<Lut>)>,
}

impl Fusion {
    /// The code of each key of the scan for a combination, `code` giving that of each column by its
    /// position; `None`: no row has it.
    pub(super) fn codes(&self, code: impl Fn(usize) -> Option<u32>) -> Option<Vec<u32>> {
        let mut codes = Vec::with_capacity(self.parts.len());
        for p in &self.parts {
            let mut members = p.members.iter();
            let mut n = code(*members.next()?)?;
            for (m, pairs) in members.zip(&p.pairs) {
                n = *pairs.get(&pair(n, code(*m)?))?;
            }
            if n as usize >= p.card.max(1) {
                return None;
            }
            codes.push(n);
        }
        Some(codes)
    }

    /// Groups of the scan.
    pub(super) fn groups(&self) -> Option<usize> {
        self.parts
            .iter()
            .try_fold(1usize, |a, p| a.checked_mul(p.card.max(1)))
    }

    /// Bytes it holds, roughly.
    pub(super) fn bytes(&self) -> usize {
        let pairs: usize = self.parts.iter().flat_map(|p| &p.pairs).map(HashMap::len).sum();
        let maps: usize = self
            .keys
            .iter()
            .filter_map(|(_, l)| l.map.as_ref())
            .map(|m| m.len())
            .sum();
        pairs.saturating_mul(24).saturating_add(maps.saturating_mul(4))
    }
}

/// The number of groups of `keys`; `None`: more than a number holds.
pub(super) fn product(keys: &[(ColId, Arc<Lut>)]) -> Option<usize> {
    keys.iter()
        .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)))
}

impl Engine<'_, '_> {
    /// The grouping `keys` of table `t` with the columns that depend on one column numbered
    /// together, when that brings it under `fits`; `None`: it does not.
    pub(super) fn fusion(
        &mut self,
        t: TabId,
        fc: &FCtx,
        keys: &[(ColId, Arc<Lut>)],
        fits: impl Fn(usize) -> bool,
    ) -> Result<Option<Arc<Fusion>>, Fail> {
        // (a grouping by the codes an export asks for has numbers of its own)
        if keys.len() < 2 || self.wanted_fps(keys).iter().any(|w| *w != 0) {
            return Ok(None);
        }
        let own = self.own_key(t)?;
        // the columns read through one column of `t`, then every column through its key
        let ways = [shares(keys).then_some(None), own.map(Some)];
        for through in ways.into_iter().flatten() {
            let cols: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
            let at = (t, cols, rel_key(fc), through);
            let kept = self.store_mut()?.fusions.get(&at).cloned();
            let f = match kept {
                Some(f) => f,
                None => {
                    let f = Arc::new(self.fused(keys, through)?);
                    let bytes = f.bytes();
                    self.keep_charge(&|| "the combinations of a dimension's columns".into(), bytes)?;
                    let store = self.store_mut()?;
                    store.fusion_bytes = store.fusion_bytes.saturating_add(bytes);
                    store.fusions.insert(at, Arc::clone(&f));
                    f
                }
            };
            if f.groups().is_some_and(&fits) {
                hit();
                return Ok(Some(f));
            }
        }
        Ok(None)
    }

    /// A column of `t` a relationship finds its rows by, that holds one value per row, none blank.
    fn own_key(&mut self, t: TabId) -> Result<Option<ColId>, Fail> {
        let n = self.rows(t)?;
        let ends: Vec<ColId> = self
            .rels
            .iter()
            .filter_map(|r| match () {
                () if r.to_t == t && r.to_one => Some(r.to),
                () if r.from_t == t && r.from_one => Some(r.from),
                () => None,
            })
            .collect();
        for c in ends {
            let d = self.col(c)?;
            if n > 0 && d.values.len() == n.saturating_add(1) && !self.has_blank_code(&d)? {
                return Ok(Some(c));
            }
        }
        Ok(None)
    }

    /// `keys` numbered together: those read through the same column, or every one through
    /// `through`, a column with one row per code.
    fn fused(&mut self, keys: &[(ColId, Arc<Lut>)], through: Option<ColId>) -> Result<Fusion, Fail> {
        let mut parts = Vec::new();
        let mut out = Vec::new();
        let mut done = vec![false; keys.len()];
        for (i, (g, l)) in keys.iter().enumerate() {
            if done.get(i).copied().unwrap_or(true) {
                continue;
            }
            let members: Vec<usize> = (i..keys.len())
                .filter(|j| through.is_some() || keys.get(*j).is_some_and(|(_, k)| k.col == l.col))
                .collect();
            for m in &members {
                if let Some(d) = done.get_mut(*m) {
                    *d = true;
                }
            }
            if members.len() == 1 {
                parts.push(Part {
                    members,
                    pairs: Vec::new(),
                    card: l.card,
                });
                out.push((*g, Arc::clone(l)));
                continue;
            }
            let from = through.unwrap_or(l.col);
            let codes = self.col(from)?.values.len();
            self.tick(codes.saturating_mul(members.len()))?;
            // the number of each code's combination so far
            let mut number: Vec<u32> = Vec::new();
            let mut pairs = Vec::with_capacity(members.len());
            let mut card = 0usize;
            for m in &members {
                let Some((_, k)) = keys.get(*m) else { continue };
                let next = self.codes_through(k, from, through.is_some(), codes)?;
                if number.is_empty() {
                    number = next;
                    card = k.card;
                    continue;
                }
                let mut met = Pairs::default();
                for (n, b) in number.iter_mut().zip(next) {
                    let new = u32::try_from(met.len()).unwrap_or(u32::MAX);
                    *n = *met.entry(pair(*n, b)).or_insert(new);
                }
                card = met.len();
                pairs.push(met);
            }
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for m in &members {
                keys.get(*m).map(|(g, _)| *g).hash(&mut h);
            }
            from.hash(&mut h);
            parts.push(Part { members, pairs, card });
            out.push((
                *g,
                Arc::new(Lut {
                    col: from,
                    map: Some(number.into()),
                    ids: None,
                    card,
                    fp: h.finish() | 1,
                    one_each: Default::default(),
                }),
            ));
        }
        Ok(Fusion { parts, keys: out })
    }

    /// The grouping column's code of each of the `codes` codes of `from`: `l`'s own column, or,
    /// with `by_row`, one that has a row per code.
    fn codes_through(&mut self, l: &Lut, from: ColId, by_row: bool, codes: usize) -> Result<Vec<u32>, Fail> {
        let of = |x: u32| match &l.map {
            Some(m) => m.get(x as usize).copied().unwrap_or(0),
            None => x,
        };
        if !by_row {
            return Ok((0..u32::try_from(codes).unwrap_or(u32::MAX)).map(of).collect());
        }
        let (key, d) = (self.col(from)?, self.col(l.col)?);
        // (the key's code 0 is no row)
        let mut out = vec![0u32; codes];
        for (k, x) in key.codes.iter().zip(d.codes.iter()) {
            if let Some(o) = out.get_mut(*k as usize) {
                *o = of(*x);
            }
        }
        Ok(out)
    }
}

/// Whether two of `keys` are read through one column.
fn shares(keys: &[(ColId, Arc<Lut>)]) -> bool {
    keys.iter()
        .enumerate()
        .any(|(i, (_, a))| keys.iter().skip(i.saturating_add(1)).any(|(_, b)| a.col == b.col))
}

#[cfg(test)]
thread_local! {
    static FUSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MOST: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Groupings answered so in this thread.
#[cfg(test)]
pub(in crate::preview::general) fn fused_groupings() -> usize {
    FUSED.with(std::cell::Cell::get)
}

/// One more grouping whose columns are numbered together, here or by `preview_eval_numbered.rs`.
pub(super) fn hit() {
    #[cfg(test)]
    FUSED.with(|c| c.set(c.get().saturating_add(1)));
}

/// The most groups of a scan before its columns are numbered together (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_most_groups(n: Option<usize>) {
    MOST.with(|c| c.set(n));
}

/// Groups one scan can number.
pub(super) fn most_groups() -> usize {
    #[cfg(test)]
    if let Some(n) = MOST.with(std::cell::Cell::get) {
        return n;
    }
    scan::MAX_GROUPS
}
