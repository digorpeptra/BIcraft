//! `EXCEPT` and `INTERSECT` of one column's values, by dictionary codes
//! (`docs/dev/column-store.md`, "Measures computed for all the cells"): the first table is the values of a model
//! column held as their codes ([`super::tuples::Tuples`]), the second one marks the codes it
//! holds, and the rows kept are read from the marks. No value is built, hashed or compared.
//! Role: compare table value

use super::super::Fail;
use super::Engine;
use super::Tab;

impl Engine<'_, '_> {
    /// The positions of `t1` that `INTERSECT(t1, t2)` (`keep`) or `EXCEPT(t1, t2)` returns;
    /// `None` unless `t1` is one model column held as codes whose values all have their own key
    /// ([`Engine::tuple_codes`]): two values are then the same row exactly when their codes are.
    pub(super) fn set_rows(&mut self, t1: &Tab, t2: &Tab, keep: bool) -> Result<Option<Vec<usize>>, Fail> {
        let Tab::Tuples { cols, .. } = t1 else {
            return Ok(None);
        };
        let [col] = cols.as_slice() else {
            return Ok(None);
        };
        let Some(c) = col.lin else {
            return Ok(None);
        };
        let Some(left) = self.tuple_codes(t1, c)? else {
            return Ok(None);
        };
        self.tick(left.len().saturating_add(t2.len()))?;
        let d = self.col(c)?;
        let mut marked = vec![false; d.values.len().max(1)];
        let mut mark = |code: u32| {
            if let Some(m) = marked.get_mut(code as usize) {
                *m = true;
            }
        };
        if let Some(right) = self.tuple_codes(t2, c)? {
            right.iter().copied().for_each(&mut mark);
        } else {
            for r in self.tab_values(t2)?.iter() {
                // (a value the column does not hold is none of `t1`'s)
                if let Some(v) = r.first()
                    && let Some(code) = self.code_of(c, v)?
                {
                    mark(code);
                }
            }
        }
        let held = |code: u32| marked.get(code as usize).copied().unwrap_or(false);
        Ok(Some(
            left.iter()
                .enumerate()
                .filter(|(_, code)| held(**code) == keep)
                .map(|(i, _)| i)
                .collect(),
        ))
    }
}
