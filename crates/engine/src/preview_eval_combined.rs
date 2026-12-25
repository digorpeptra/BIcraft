//! `COUNTROWS(SUMMARIZE(T, T[a], T[b]))`, the combinations of a table's columns its rows hold (the
//! tasks of a job, the products of a customer): the distinct values of the column of most values for
//! each combination of the others, added up. One grouped scan serves every cell of a visual
//! (`docs/storage-engine.md`, "Combinations counted").
//! Role: count table row (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::fused::most_groups;
use super::{Agg, ColId, Engine, Fail, Filter, Lut, MAX_ENTRY_BYTES, Scope, V};

/// Most groups added for one cell.
const MAX_ADDED: usize = 1 << 22;

impl Engine<'_, '_> {
    /// The rows of `SUMMARIZE(args)` in the context of `s`, when it groups a model table by columns of
    /// its own alone; `None`: another path.
    pub(super) fn count_summarized(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Option<V>, Fail> {
        let [Some(Expr::Name { name, .. }), columns @ ..] = args else {
            return Ok(None);
        };
        if columns.is_empty() || s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let mut cols: Vec<ColId> = Vec::with_capacity(columns.len());
        for e in columns {
            match e.as_ref().and_then(|e| self.own_column(e, t)) {
                // (one column twice is an error of SUMMARIZE)
                Some(c) if !cols.contains(&c) => cols.push(c),
                _ => return Ok(None),
            }
        }
        // the virtual blank row would be one more combination
        if self.has_blank_row(t)? {
            return Ok(None);
        }
        // the filters of one code are groups of the scan, the same for every cell
        let (filters, mut base) = self.split_filters(s.fc, t, 0)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut codes: Vec<u32> = Vec::new();
        let mut held: Vec<Vec<Filter>> = Vec::new();
        for (g, set, l, fs) in filters {
            match set.as_slice() {
                [code] => {
                    keys.push((g, l));
                    codes.push(*code);
                    held.push(fs);
                }
                _ => base.extend(fs),
            }
        }
        // (a column a cell holds one value of adds no combination)
        let told = |c: &ColId, (g, l): &(ColId, Arc<Lut>), code: u32| {
            g == c || l.col == *c && code != 0 && l.one_each()
        };
        cols.retain(|c| !keys.iter().zip(&codes).any(|(k, code)| told(c, k, *code)));
        for c in &cols {
            if !self.own_keys(*c)? {
                return Ok(None);
            }
        }
        let mut sized = Vec::with_capacity(cols.len());
        for c in cols {
            sized.push((self.col(c)?.values.len(), c));
        }
        sized.sort_unstable();
        let Some((_, counted)) = sized.pop() else {
            return Ok(None);
        };
        let mut added = 1usize;
        let mut others = Vec::with_capacity(sized.len());
        for (_, c) in sized {
            let Some(l) = self.group_lut(s.fc, t, c)? else {
                return Ok(None);
            };
            added = added.saturating_mul(l.card.max(1));
            others.push((c, l));
        }
        let d = self.col(counted)?;
        let per_group = Self::group_bytes(Agg::Distinct, d.values.len());
        let most = most_groups().min(MAX_ENTRY_BYTES / per_group.max(1));
        if added > MAX_ADDED.min(most) {
            return Ok(None);
        }
        // the filters of most values go back to the rows read while the groups are too many
        while super::fused::product(&keys)
            .and_then(|k| k.checked_mul(added))
            .is_none_or(|n| n > most)
        {
            let largest = keys.iter().enumerate().max_by_key(|(_, (_, l))| l.card);
            let Some(i) = largest.map(|(i, _)| i) else {
                return Ok(None);
            };
            keys.remove(i);
            codes.remove(i);
            base.extend(held.remove(i));
        }
        keys.extend(others);
        let n = self.rows(t)?;
        let Some(entry) = self.entry(Agg::Distinct, counted, &d, t, n, s.fc, base, &keys)? else {
            return Ok(None);
        };
        // the groups of the cell: a run of them when there is one for every combination, else those
        // whose numbers stand for the codes of its filters
        let groups: Vec<usize> = match &entry.by {
            None => {
                codes.resize(keys.len(), 0);
                let first = entry.group(&codes);
                first.map_or(Vec::new(), |first| (first..first.saturating_add(added)).collect())
            }
            Some(by) => {
                let mut own = vec![0u32; entry.columns()];
                let mut w = super::numbered::Work::default();
                let held = by.groups();
                self.tick(held)?;
                (0..held)
                    .filter(|g| {
                        by.codes(*g, &mut w, &mut own);
                        own.starts_with(&codes)
                    })
                    .collect()
            }
        };
        self.tick(groups.len())?;
        let mut count = 0.0;
        for g in groups {
            if let V::Num(k) = self.value_of(Agg::Distinct, counted, &d, &entry, g)? {
                count += k;
            }
        }
        hit();
        Ok(Some(if count > 0.0 { V::Num(count) } else { V::Blank }))
    }
}

/// One more count of combinations, for one cell or for every cell of a grouping.
pub(super) fn hit() {
    #[cfg(test)]
    COMBINED.with(|c| c.set(c.get().saturating_add(1)));
}

#[cfg(test)]
thread_local! {
    static COMBINED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts given so in this thread.
#[cfg(test)]
pub(in crate::preview::general) fn combined_counts() -> usize {
    COMBINED.with(std::cell::Cell::get)
}
