//! The members of the cells of a grouping, counted in place of being listed (`docs/dev/column-store.md`,
//! "Measures computed for all the cells"): the key whose codes stand for the members of a column, and whether the values of a
//! column add up exactly whatever the order, so that the sums of the members are the sum of the cell.
//! Role: evaluate measure row (fast-path)

use std::sync::Arc;

use bicraft_scan::pool::Once as _;

use super::super::Lut;
use super::{ColId, Done, Engine, FCtx, TabId};

/// The most a sum of whole numbers may reach for a double to hold every partial sum.
const WHOLE: u128 = 1 << 53;

impl Engine<'_, '_> {
    /// The column of `t` that tells the values of `c`, a column of another table: the key that reaches
    /// it, when each of its codes leads to a value of its own.
    pub(super) fn key_of_members(&mut self, c: ColId, t: TabId, fc: &FCtx) -> Done<Option<ColId>> {
        let l: Arc<Lut> = match self.group_lut(fc, t, c)? {
            Some(l) if !l.numbers_rows() && l.col != c => l,
            _ => return Ok(None),
        };
        let Some(map) = &l.map else {
            return Ok(None);
        };
        // (the filters on the other columns of its table: a member is one row of it)
        if self.unique_col(self.col_table(c)?)? != Some(c) {
            let d = self.col(c)?;
            let n = self.rows(self.col_table(c)?)?;
            if d.values.len() != n.saturating_add(1) || self.blank_code_kept(&d)? {
                return Ok(None);
            }
        }
        self.tick(map.len())?;
        let mut met = vec![0u64; l.card.div_ceil(64).max(1)];
        for to in map.iter() {
            let Some(w) = met.get_mut(*to as usize / 64) else {
                return Ok(None);
            };
            if *w >> (to % 64) & 1 != 0 {
                return Ok(None);
            }
            *w |= 1 << (to % 64);
        }
        Ok(Some(l.col))
    }

    /// Whether the sums of `c` over any rows are exact, and none of them overflows.
    pub(super) fn sums_exactly(&mut self, c: ColId) -> Done<bool> {
        let d = self.col(c)?;
        let n = self.rows(self.col_table(c)?)?;
        let (values, most) = match d.kinds().0 {
            true => (self.cur_codes(&d), i64::MAX.unsigned_abs().into()),
            false => (self.int_codes(c, &d)?, WHOLE),
        };
        let Some(values) = values else {
            return Ok(false);
        };
        self.tick(values.len())?;
        // (kept with the column: it is asked for each question that adds it)
        let of = || values.iter().flatten().map(|v| v.unsigned_abs()).max();
        let largest = *d.derived.get().largest.once(|| of().unwrap_or(0));
        Ok(u128::from(largest).saturating_mul(n as u128) < most)
    }
}
