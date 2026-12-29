//! The groups of a `SUMMARIZE` over the rows of a model table, read from the codes of its group-by
//! columns: two rows are in one group when each column's values are one stored value
//! ([`super::tables::stored_row_key`]), which is found once per value of the column, not once per
//! row, and only a group's first row is read as values. A related column's value is found once per
//! value of the key that leads to it, and a column an iterator added (`ADDCOLUMNS`) has its values
//! numbered as they are met.
//! Role: group table row (fast-path)

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use bicraft_scan::pool;

use super::super::store::{ColData, Key};
use super::Mix;
use super::tables::GroupCol;
use super::tuples::Held;
use super::{Engine, Ext, Fail, NONE, Scope, Tab, V};

/// Rows or values read between two checks of the time limit.
const BLOCK: usize = 65_536;

/// The groups of one level: the values of each and, when asked, the positions of its rows.
pub(super) type Groups = Vec<(Vec<V>, Vec<usize>)>;

/// Each value's place in the order of the first rows.
pub(super) type FirstRows = HashMap<Option<Key>, usize>;

/// A group-by column as read from the rows of the summarized table.
pub(super) struct GroupCodes {
    /// The column of the summarized table read: the group-by column, or the key of the
    /// relationship that leads to it.
    from: Arc<ColData>,
    /// For a related column, the code of its value per code of `from` ([`NONE`]: no row, blank).
    to: Option<Vec<u32>>,
    /// The group-by column.
    data: Arc<ColData>,
    /// Per code of `data`, the number of its stored value (0: blank).
    class: Vec<u32>,
    /// How many of them there are, the blank included.
    classes: usize,
    added: Option<Added>,
}

/// A column added to the rows.
struct Added {
    ext: Arc<Ext>,
    /// Its place among those added.
    at: usize,
    /// The number of each row's value, by the row's position.
    class: Vec<u32>,
}

impl GroupCodes {
    /// The code of `data` in row `row` of the summarized table; `None`: blank.
    fn code(&self, row: u32) -> Option<u32> {
        let code = self.from.codes.get(row as usize)?;
        match &self.to {
            None => Some(code),
            Some(to) => to.get(code as usize).copied().filter(|c| *c != NONE),
        }
    }

    /// The number of the value of the row `row`, at the position `i` of the rows summarized.
    pub(super) fn class(&self, i: usize, row: u32) -> u32 {
        if let Some(a) = &self.added {
            return a.class.get(i).copied().unwrap_or(0);
        }
        self.code(row)
            .and_then(|c| self.class.get(c as usize))
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn classes(&self) -> usize {
        self.classes
    }

    fn value(&self, i: usize, row: u32) -> V {
        if let Some(a) = &self.added {
            return a.ext.vals.cell(i, a.at).map_or(V::Blank, Cow::into_owned);
        }
        self.code(row)
            .map_or(V::Blank, |c| V::of_code(&self.data.values, c))
    }
}

impl Engine<'_, '_> {
    /// How each of `groups` is read from the rows of `t`; `None` for a column that is not (a
    /// relationship without its keys' rows, a column that fails to load).
    /// `most`: the most values worth numbering for it.
    pub(super) fn group_codes(
        &mut self,
        t: &Tab,
        g: &GroupCol,
        s: &Scope,
        most: usize,
    ) -> Result<Option<GroupCodes>, Fail> {
        let Tab::Rows { table, ext, .. } = t else {
            return Ok(None);
        };
        let own = self.value_cols(*table).len();
        if let (Some(ext), Some(at)) = (ext, g.pos.and_then(|p| p.checked_sub(own))) {
            return self.added_codes(ext, at);
        }
        let (c, hops) = match g.pos {
            Some(p) => (self.value_cols(*table).get(p).copied(), Some(Vec::new())),
            None => (
                g.col.lin,
                match g.col.lin {
                    Some(c) => super::hops_to(&self.expanded_in(s.fc, *table), self.col_table(c)?),
                    None => None,
                },
            ),
        };
        let (Some(c), Some(hops)) = (c, hops) else {
            return Ok(None);
        };
        let Ok(data) = self.col(c) else {
            return Ok(None);
        };
        // the relationships from a row to its row of the column's table: the codes, their codes
        // on the other side, the first row of each
        let mut via = Vec::with_capacity(hops.len());
        for r in hops {
            let Some((from, to)) = self.rels.get(r).map(|r| (r.from, r.to)) else {
                return Ok(None);
            };
            let (Ok(from), Ok(map), Ok(to)) = (self.col(from), self.rel_map(r, true), self.col(to)) else {
                return Ok(None);
            };
            let Some(first) = to.rows_of_codes() else {
                return Ok(None);
            };
            via.push((from, map, first));
        }
        let keyed = via.first().map_or(0, |(from, ..)| from.values.len());
        if data.values.len().saturating_add(keyed) > most {
            return Ok(None);
        }
        let row_of = |(_, map, first): &(Arc<ColData>, Arc<Vec<u32>>, Arc<Vec<u32>>), code: u32| {
            let to = *map.get(code as usize)?;
            first.get(to as usize).copied().filter(|r| *r != NONE)
        };
        let to = via.first().map(|head| {
            let codes = 0..u32::try_from(head.0.values.len()).unwrap_or(u32::MAX);
            codes
                .map(|code| {
                    let mut row = row_of(head, code);
                    for hop in via.iter().skip(1) {
                        row = row.and_then(|r| row_of(hop, hop.0.codes.get(r as usize)?));
                    }
                    row.map_or(NONE, |r| data.codes.get(r as usize).unwrap_or(0))
                })
                .collect::<Vec<u32>>()
        });
        let Some((class, classes)) = self.stored_classes(&data) else {
            return Ok(None);
        };
        Ok(Some(GroupCodes {
            from: via
                .into_iter()
                .next()
                .map_or_else(|| Arc::clone(&data), |(from, ..)| from),
            to,
            data,
            class,
            classes,
            added: None,
        }))
    }

    /// How the column `at` of those `ext` added to rows is read.
    fn added_codes(&mut self, ext: &Arc<Ext>, at: usize) -> Result<Option<GroupCodes>, Fail> {
        let n = ext.vals.len();
        self.tick(n)?;
        let _held = self.charge_bytes(
            &|| format!("the values of a column added to {n} rows"),
            n.saturating_mul(4),
        )?;
        let texts = self.text_keys();
        let found = match ext.vals.held(at) {
            // (numbered when it was made)
            Some(Held::Made { data, codes }) => Some((codes.to_vec(), data.values.len())),
            _ => {
                let keys = pool::map(n.div_ceil(BLOCK), |b| {
                    let from = b.saturating_mul(BLOCK);
                    let rows = from..from.saturating_add(BLOCK).min(n);
                    rows.map(|i| ext.vals.cell(i, at).and_then(|v| v.stored_key(&texts)))
                        .collect::<Vec<Option<Key>>>()
                });
                keys.and_then(|k| numbered(k.into_iter().flatten(), n))
            }
        };
        let Some((class, classes)) = found else {
            return Ok(None);
        };
        #[cfg(test)]
        ADDED.with(|h| h.set(h.get() + 1));
        let none = Arc::new(ColData::from_stored(Vec::new()).map_err(Fail::Miss)?);
        Ok(Some(GroupCodes {
            from: Arc::clone(&none),
            to: None,
            data: none,
            class: Vec::new(),
            classes,
            added: Some(Added {
                ext: Arc::clone(ext),
                at,
                class,
            }),
        }))
    }

    /// Per code of a column, the number of its stored value, from 1 in the order of the codes (0:
    /// blank), and how many numbers there are; `None` when a worker failed.
    fn stored_classes(&self, d: &ColData) -> Option<(Vec<u32>, usize)> {
        let texts = self.text_keys();
        let codes = d.values.len();
        // (read here, for the threads that make the keys; each reads its own values alone)
        if !d.values.ready() {
            return None;
        }
        let keys = pool::map(codes.div_ceil(BLOCK), |b| {
            let from = b.saturating_mul(BLOCK);
            (from..from.saturating_add(BLOCK).min(codes))
                .map(|code| V::of_cell(&d.values.cell(code)).stored_key(&texts))
                .collect::<Vec<Option<Key>>>()
        })?;
        numbered(keys.into_iter().flatten(), d.values.len())
    }

    /// The rows `rows` in groups, in the order of their first rows, the columns `rolled` (positions
    /// in `cols`) blank; `members`: with the positions of each group's rows. `full(n)` refuses `n`
    /// groups. `None` when the groups do not fit a number.
    pub(super) fn groups_of_codes(
        &mut self,
        rows: &[u32],
        cols: &[GroupCodes],
        rolled: &[usize],
        members: bool,
        full: &dyn Fn(usize) -> Result<(), Fail>,
    ) -> Result<Option<Groups>, Fail> {
        let kept: Vec<&GroupCodes> = cols
            .iter()
            .enumerate()
            .filter(|(i, _)| !rolled.contains(i))
            .map(|(_, c)| c)
            .collect();
        let span = kept
            .iter()
            .try_fold(1u64, |n, c| n.checked_mul(u64::try_from(c.classes).ok()?));
        if span.is_none() {
            return Ok(None);
        }
        let mut index: HashMap<u64, usize, BuildHasherDefault<Mix>> = HashMap::default();
        let mut found: Groups = Vec::new();
        for (b, block) in rows.chunks(BLOCK).enumerate() {
            self.tick(block.len().saturating_mul(cols.len().max(1)))?;
            for (i, row) in block.iter().enumerate() {
                let i = b.saturating_mul(BLOCK).saturating_add(i);
                // (below `span`: no overflow)
                let id = kept.iter().fold(0u64, |n, c| {
                    n.wrapping_mul(c.classes as u64)
                        .wrapping_add(u64::from(c.class(i, *row)))
                });
                let next = found.len();
                let at = *index.entry(id).or_insert(next);
                if at == next {
                    full(next.saturating_add(1))?;
                    let value = |(gi, c): (usize, &GroupCodes)| match rolled.contains(&gi) {
                        true => V::Blank,
                        false => c.value(i, *row),
                    };
                    found.push((cols.iter().enumerate().map(value).collect(), Vec::new()));
                }
                if members && let Some((_, m)) = found.get_mut(at) {
                    m.push(i);
                }
            }
        }
        Ok(Some(found))
    }

    /// Each value of each column at its place in the order of their first rows.
    pub(super) fn first_rows_of_codes(
        &mut self,
        rows: &[u32],
        cols: &[GroupCodes],
    ) -> Result<Vec<FirstRows>, Fail> {
        let texts = self.text_keys();
        let mut out = Vec::with_capacity(cols.len());
        for c in cols {
            self.tick(rows.len())?;
            let mut met = vec![false; c.classes];
            let mut first = FirstRows::new();
            for (i, row) in rows.iter().enumerate() {
                if let Some(m) = met.get_mut(c.class(i, *row) as usize)
                    && !*m
                {
                    *m = true;
                    let n = first.len();
                    first.insert(c.value(i, *row).stored_key(&texts), n);
                    if first.len() == c.classes {
                        break;
                    }
                }
            }
            out.push(first);
        }
        Ok(out)
    }
}

/// The number of each key, from 1 in the order they are met (0: none), of about `n`, and how many
/// numbers there are.
fn numbered(keys: impl Iterator<Item = Option<Key>>, n: usize) -> Option<(Vec<u32>, usize)> {
    let mut numbers: HashMap<Key, u32> = HashMap::with_capacity(n.min(1 << 20));
    let mut class = Vec::with_capacity(n);
    for key in keys {
        class.push(match key {
            None => 0,
            Some(k) => {
                let next = u32::try_from(numbers.len()).ok()?.checked_add(1)?;
                *numbers.entry(k).or_insert(next)
            }
        });
    }
    Some((class, numbers.len().saturating_add(1)))
}

#[cfg(test)]
thread_local! {
    /// Columns added to rows whose values were numbered, for the tests.
    static ADDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Columns added to rows numbered so far on this thread.
#[cfg(test)]
pub(super) fn added_hits() -> usize {
    ADDED.with(std::cell::Cell::get)
}
