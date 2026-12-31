//! One scan for a grouping asked again and again under one value of another column after another. A product's
//! rank in its family, `RANKX(ALL(Product[Name]), [Sales])` with the family on the rows, asks the sales of
//! every product under each family: a scan of the facts for each. The second time, the facts are grouped by
//! the family too, once, and each family's groups are read off that scan; from the first family on when it is
//! kept already, as the visual's own values are. A group holds the same rows either way.
//!
//! Role: group filter (fast-path)

use std::sync::Arc;

use super::{
    Acc, Agg, ColData, ColId, Engine, Entry, EntryKey, FCtx, Fail, Lut, MAX_ENTRY_BYTES, TabId, scan,
};
use crate::preview::bound;
use crate::preview::general::FKind;

/// Groups the scan by both may make for each row of the facts, and whatever the rows, to be read after one
/// other value. With more, those the rows hold have to be numbered first.
const GROUPS_PER_ROW: usize = 4;
const FEW_GROUPS: usize = 1 << 14;
/// Groups of a scan by both that a core keeps near; and with more, the other values asked before it is worth it: the
/// rows are then sorted by group, which takes as long as three scans or so of one value each.
const NEAR_GROUPS: usize = crate::preview::limit(1 << 17, 1 << 10);
const OTHERS_FAR: usize = 3;
/// The other values asked before that is worth it, and the rows for each group of one value: finding the
/// place of a group among the numbered ones costs as much as reading some rows.
const OTHERS: usize = crate::preview::limit(8, 2);
const ROWS_PER_GROUP: usize = crate::preview::limit(32, 1);
/// Most groupings remembered.
const REMEMBERED: usize = 1 << 10;

/// What is known of a grouping asked under one value of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// Under this value last, and under how many in turn.
    Under(u32, usize),
    /// Its scan by both does not give the groups of one value.
    Never,
}

impl Engine<'_, '_> {
    /// The groups `keys` of an aggregation under `base`, read off the scan that groups by the column of one of
    /// its filters too, when that filter keeps one value and the grouping was asked under another one.
    pub(super) fn of_a_family(
        &mut self,
        (agg, c, d): (Agg, ColId, &ColData),
        (t, n): (TabId, usize),
        base: &FCtx,
        keys: &[(ColId, Arc<Lut>)],
        key: &EntryKey,
    ) -> Result<Option<Acc>, Fail> {
        let known = |l: &Arc<Lut>| !l.numbers_rows();
        if !matches!(agg, Agg::Sum | Agg::Avg | Agg::CountRows)
            || keys.is_empty()
            || !keys.iter().all(|(_, l)| known(l))
            || key.wanted.iter().any(|w| *w != 0)
        {
            return Ok(None);
        }
        // the last filter of one value: a cell's own come after the visual's
        let one = base.filters.iter().enumerate().rev().find_map(|(i, f)| {
            let (FKind::Code(code), [y]) = (&f.kind, f.cols.as_slice()) else {
                return None;
            };
            Some((i, *y, *code))
        });
        let Some((at, y, code)) = one else {
            return Ok(None);
        };
        if keys.iter().any(|(g, _)| *g == y) {
            return Ok(None);
        }
        // (how the rows reach that column is looked up once it is worth it: a table of its rows)
        let card = self.col(y)?.values.len().max(1);
        let groups = keys
            .iter()
            .fold(1usize, |n, (_, l)| n.saturating_mul(l.card.max(1)));
        let both = groups.saturating_mul(card);
        let numbered = both > n.saturating_mul(GROUPS_PER_ROW).max(bound(FEW_GROUPS, 2));
        let others = match numbered {
            true => OTHERS,
            false if both > NEAR_GROUPS => OTHERS_FAR,
            false => 1,
        };
        if numbered && groups > n / ROWS_PER_GROUP {
            return Ok(None);
        }
        // the grouping by both, without that filter
        let mut whole = base.child();
        whole.filters.remove(at);
        let mut fps = Vec::with_capacity(whole.filters.len());
        for f in &whole.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let mut asked = key.clone();
        (asked.base, asked.wanted) = (fps, vec![0; keys.len() + 1]);
        // that scan is kept, whatever the place of the column among its keys
        for at in (0..=keys.len()).rev() {
            let mut kept = asked.clone();
            kept.groups.insert(at, y);
            if let Some(e) = self.store_mut()?.entries.get(&kept).map(Arc::clone) {
                return Ok(one_value(&e, keys, groups, at, code));
            }
        }
        asked.groups.push(y);
        let before = &mut self.store_mut()?.families;
        let met = match before.get(&asked) {
            Some(Asked::Never) => return Ok(None),
            Some(Asked::Under(last, met)) => met.saturating_add(usize::from(*last != code)),
            None => 0,
        };
        if before.len() >= REMEMBERED {
            before.clear();
        }
        before.insert(asked.clone(), Asked::Under(code, met));
        if met < others {
            return Ok(None);
        }
        let by = self.group_lut(base, t, y)?;
        let Some(by) = by.filter(|l| known(l) && (code as usize) < l.card) else {
            self.store_mut()?.families.insert(asked, Asked::Never);
            return Ok(None);
        };
        let mut keys = keys.to_vec();
        keys.push((y, by));
        let filters = whole.filters.clone();
        let entry = self.entry(agg, c, d, t, n, &whole, filters, &keys)?;
        let last = keys.len().saturating_sub(1);
        let own = entry.and_then(|e| one_value(&e, keys.get(..last)?, groups, last, code));
        if own.is_none() {
            self.store_mut()?.families.insert(asked, Asked::Never);
        }
        Ok(own)
    }
}

/// The `groups` of `keys` under the value `code` of the column that is the key `at` of the entry `e`; `None`:
/// not read from such a state.
fn one_value(e: &Entry, keys: &[(ColId, Arc<Lut>)], groups: usize, at: usize, code: u32) -> Option<Acc> {
    let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
    let mut own = vec![0u32; cards.len()];
    let mut codes = Vec::with_capacity(cards.len().saturating_add(1));
    let mut places = Vec::with_capacity(groups);
    for g in 0..groups {
        super::iterx::decode(&cards, g, &mut own);
        codes.clear();
        codes.extend(own.iter().take(at));
        codes.push(code);
        codes.extend(own.iter().skip(at));
        places.push(e.group(&codes));
    }
    #[cfg(test)]
    FAMILIES.with(|f| f.set(f.get().saturating_add(1)));
    groups_of(&e.acc, &places)
}

/// The groups `places` of `acc` (`None`: one that holds no row), in turn; `None`: not of such a state.
fn groups_of(acc: &Acc, places: &[Option<usize>]) -> Option<Acc> {
    let of = |v: &[u64]| -> Vec<u64> {
        let at = |g: &Option<usize>| g.and_then(|g| v.get(g)).copied().unwrap_or(0);
        places.iter().map(at).collect()
    };
    let sums = |v: &scan::Sums| {
        let at = |g: &Option<usize>| g.map_or((0, 0), |g| v.get(g));
        let (sums, counts) = places.iter().map(at).unzip();
        scan::Sums::new(sums, counts)
    };
    Some(match acc {
        Acc::Rows(v) => Acc::Rows(of(v)),
        Acc::Cur(v) => Acc::Cur(sums(v)),
        Acc::Int(v) => Acc::Int(sums(v)),
        Acc::Real(grid, v) => Acc::Real(*grid, sums(v)),
        Acc::Moments(grid, v) => {
            let at = |g: &Option<usize>| g.and_then(|g| v.get(g)).copied().unwrap_or_default();
            Acc::Moments(*grid, places.iter().map(at).collect())
        }
        Acc::Hist(h, _) => {
            let mut out = scan::Histogram::new(places.len(), h.card, MAX_ENTRY_BYTES / 8)?;
            for (g, own) in places.iter().zip(out.counts.chunks_mut(h.card.max(1))) {
                if let Some(g) = g {
                    own.iter_mut().zip(h.group(*g)).for_each(|(o, n)| *o = *n);
                }
            }
            Acc::Hist(out, super::found::Found::default())
        }
        _ => return None,
    })
}

#[cfg(test)]
thread_local! {
    /// Groupings read off a scan by a family too, for the tests.
    pub(in crate::preview::general) static FAMILIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
