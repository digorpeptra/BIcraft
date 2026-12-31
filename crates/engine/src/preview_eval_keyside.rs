//! A filter on a dimension larger than the facts that read it, applied to the keys the facts hold
//! (`docs/dev/storage-engine.md`, "A dimension larger than its facts").
//!
//! The usual way goes from the dimension: the rows its filters leave, the keys of those rows, then
//! which of the facts' keys are among them. Each step reads every member, and all but the first on
//! one thread. A table of contributions by a million members, of whom a quarter ever paid, needs the answer
//! for that quarter alone: each key the facts hold leads to its member's row, where the filters are looked
//! up.
//!
//! Role: filter relationship (fast-path)

use std::sync::Arc;

use super::super::store::ColData;
use super::{ColId, Dir, Engine, FCtx, FKind, Fail, NONE, TabId, internal};
use crate::preview::limit;

/// Fewest rows of a dimension whose filters are looked up from the facts' keys.
const MANY_MEMBERS: usize = limit(1 << 14, 8);

/// Members read in their order in the time one is looked up from a key, in no order.
const MEMBERS_PER_KEY: usize = limit(8, 1);

/// The rows of the dimension a filter leaves: the codes of one of its columns.
struct Kept {
    col: Arc<ColData>,
    codes: Allowed,
}

enum Allowed {
    One(u32),
    Set(Arc<Vec<bool>>),
}

impl Kept {
    fn holds(&self, row: usize) -> bool {
        let Some(code) = self.col.codes.get(row) else {
            return false;
        };
        match &self.codes {
            Allowed::One(x) => code == *x,
            Allowed::Set(a) => a.get(code as usize).copied().unwrap_or(false),
        }
    }
}

/// Whether a row's code is read at once: not from a file, a segment at a time.
fn in_memory(d: &ColData) -> bool {
    !d.codes.as_packed().is_some_and(bicraft_scan::Packed::is_lazy)
}

impl Engine<'_, '_> {
    /// What [`Engine::propagate_codes`] gives of the rows of `one` that `fc` leaves, for the table at the
    /// many end of relationship `r`: its column, which of its codes are allowed, and whether its virtual
    /// blank row is. `None`: nothing filters `one`, or it is not much larger than the keys that read
    /// it, or its rows are not found by a key's code: the usual way.
    pub(super) fn keys_kept(
        &mut self,
        fc: &FCtx,
        one: TabId,
        r: usize,
        visited: &mut [bool],
    ) -> Result<Option<(ColId, Vec<bool>, bool)>, Fail> {
        // (nothing filters them: neither their number nor their keys, which may wait to be numbered, are asked for. A
        // DirectQuery table would be read from its source for it)
        if !fc.filters.iter().any(|f| f.table == one) {
            let reach = self.reach(fc, one)?;
            if !(fc.filters.iter()).any(|f| reach.get(f.table).copied().unwrap_or(true)) {
                return Ok(None);
            }
        }
        let Some(rel) = self.rels.get(r) else {
            return internal();
        };
        if rel.from_one || !rel.to_one || rel.to_t != one {
            return Ok(None);
        }
        let (many_c, one_c) = (rel.from, rel.to);
        // (a table whose data is not there stops only who needs it: the usual way tells)
        let Ok(rows) = self.rows(one) else {
            return Ok(None);
        };
        if rows < MANY_MEMBERS {
            return Ok(None);
        }
        // (the filters that are codes of one column)
        let mut own = Vec::new();
        for f in fc.filters.iter().filter(|f| f.table == one) {
            let codes = match &f.kind {
                FKind::Code(x) => Allowed::One(*x),
                FKind::Codes(a) => Allowed::Set(Arc::clone(a)),
                FKind::Limits(l) => Allowed::Set(Arc::clone(l.codes())),
                _ => return Ok(None),
            };
            let Some(c) = f.cols.first().copied() else {
                return internal();
            };
            own.push((c, codes));
        }
        // each member has a key of its own, whose code tells the row
        let (keys, held) = (self.col(one_c)?, self.col(many_c)?);
        if !keys.one_each() || held.values.len().saturating_mul(MEMBERS_PER_KEY) > rows {
            return Ok(None);
        }
        let mut kept = Vec::with_capacity(own.len());
        let mut blank = true;
        for (c, codes) in own {
            blank &= match &codes {
                Allowed::One(x) => *x == 0,
                Allowed::Set(a) => a.first().copied().unwrap_or(false),
            };
            let col = self.col(c)?;
            if !in_memory(&col) {
                return Ok(None);
            }
            kept.push(Kept { col, codes });
        }
        // the tables that filter `one` in turn (a snowflake's), as [`Engine::mask_from`] meets them
        let mut far = Vec::new();
        for x in (0..self.rels.len()).filter(|x| *x != r) {
            let (active, dir) = self.rel_state(fc, x);
            let Some(rel) = self.rels.get(x).filter(|_| active && dir != Dir::None) else {
                continue;
            };
            let (other, one_is_from, c) = if rel.from_t == one {
                (rel.to_t, true, rel.from)
            } else if rel.to_t == one {
                (rel.from_t, false, rel.to)
            } else {
                continue;
            };
            let flows = one_is_from || dir == Dir::Both;
            if flows && other != one && !visited.get(other).copied().unwrap_or(true) {
                far.push((x, other, one_is_from, c));
            }
        }
        for (_, _, _, c) in &far {
            if !in_memory(&*self.col(*c)?) {
                return Ok(None);
            }
        }
        if let Some(v) = visited.get_mut(one) {
            *v = true;
        }
        for (x, other, one_is_from, _) in far {
            let Some(sub) = self.mask_from(fc, other, Some(x), visited, 2)? else {
                continue;
            };
            let (c, allowed, b) = self.propagate_codes(x, !one_is_from, &sub)?;
            blank &= b;
            kept.push(Kept {
                col: self.col(c)?,
                codes: Allowed::Set(Arc::new(allowed)),
            });
        }
        if let Some(v) = visited.get_mut(one) {
            *v = false;
        }
        if kept.is_empty() {
            return Ok(None);
        }
        let member = self.rel_map(r, true)?;
        self.tick(member.len().saturating_mul(kept.len()))?;
        let allowed = bicraft_scan::pool::table(member.len(), |code| match member.get(code) {
            // (the facts of no member, under the blank row)
            None | Some(&NONE) => blank,
            Some(key) => (*key as usize)
                .checked_sub(1)
                .is_some_and(|row| kept.iter().all(|k| k.holds(row))),
        });
        let none = allowed.first().copied().unwrap_or(false);
        #[cfg(test)]
        KEYS_KEPT.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some((many_c, allowed, none)))
    }
}

#[cfg(test)]
thread_local! {
    /// Filters applied to the keys the facts hold (tests).
    static KEYS_KEPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "preview_eval_keyside_tests.rs"]
mod tests;
