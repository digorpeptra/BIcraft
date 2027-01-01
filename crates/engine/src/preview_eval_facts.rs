//! The facts of a column ([`super::super::facts`]) in an evaluation: an aggregation of a column over every row of its
//! table is answered from them, without the column being read when an earlier session kept them, and what an
//! evaluation finds over every row becomes one.
//!
//! Every row: no filter reaches the table, no role is held to, the table is imported. A question under a role
//! never asks what is known of the rows it does not see, and leaves nothing for others.
//!
//! Role: find column value (fast-path)

use std::sync::Arc;

use super::super::Agg;
use super::super::facts::{self, Facts};
use super::super::store::{ColData, model_table};
use super::trace;
use super::{ColId, Engine, FCtx, Fail, V, as_num, held_codes, spread};

impl Engine<'_, '_> {
    /// Whether an aggregation of `c` in `fc` reads every row of an imported table, for whoever asks.
    fn over_all(&mut self, c: ColId, fc: &FCtx) -> Result<bool, Fail> {
        if !facts::on() || self.ctx.st.security.is_some() || self.ctx.st.dq_model.is_some() {
            return Ok(false);
        }
        let t = self.col_table(c)?;
        if self.cols.get(c).is_none_or(|i| i.row_number) {
            return Ok(false);
        }
        if !fc.filters.is_empty() {
            let reach = self.reach(fc, t)?;
            if (fc.filters.iter()).any(|f| reach.get(f.table).copied().unwrap_or(true)) {
                return Ok(false);
            }
        }
        let Some(info) = self.tabs.get(t) else {
            return Ok(false);
        };
        let imported = model_table(self.ctx.model, &info.name)
            .is_some_and(|m| !crate::storage_mode::is_direct_query(self.ctx.model, m));
        Ok(imported && !self.ctx.st.dq_used.contains(&info.lower))
    }

    /// The facts of `c` where its data are in memory, read or as an import left them.
    fn facts_of(&mut self, c: ColId) -> Option<Arc<Facts>> {
        let info = self.cols.get(c)?;
        if let Some(d) = &info.data {
            return Some(d.derived.facts());
        }
        let (t, column) = (info.table, info.name.to_lowercase());
        if let Some(waiting) = self.waiting(t).and_then(|table| table.waiting.get(&column)) {
            return Some(waiting.facts());
        }
        let key = (self.tabs.get(t)?.lower.clone(), column);
        if let Some((_, table)) = self.ctx.st.literal.get(&key.0) {
            let held = table.as_ref().ok()?.columns.get(&key.1)?;
            return Some(held.derived.facts());
        }
        let read = self.ctx.st.columns.get(&key).and_then(|c| c.as_ref().ok());
        read.map(|d| d.derived.facts())
    }

    /// `agg(c)` in `fc` when it is a fact.
    pub(super) fn whole_known(&mut self, agg: Agg, c: ColId, fc: &FCtx) -> Result<Option<V>, Fail> {
        if agg == Agg::CountRows || !self.over_all(c, fc)? {
            return Ok(None);
        }
        let found = match self.facts_of(c).and_then(|f| f.get(agg)) {
            Some(v) => Some(v),
            None => self.known_earlier(agg, c)?,
        };
        if found.is_some() {
            #[cfg(test)]
            facts::GIVEN.with(|g| g.set(g.get().saturating_add(1)));
            if self.tracing() {
                let t = self.col_table(c)?;
                self.trace_begin(trace::Kind::Aggregate(agg), t, &[c], &[], &[]);
                self.trace_cache(trace::Cache::Hit);
                self.trace_end(true, Some(1));
            }
        }
        Ok(found)
    }

    /// `agg` over the column `c` of the stored data, as this session found it before it let go of the column, or an
    /// earlier one.
    fn known_earlier(&mut self, agg: Agg, c: ColId) -> Result<Option<V>, Fail> {
        let s = self.ctx.s;
        let Some(key) = self.stored_key(c) else {
            return Ok(None);
        };
        let read = self.ctx.st.outlasting_facts(&key).and_then(|f| f.get(agg));
        if read.is_some() && self.is_stored(c) {
            return Ok(read);
        }
        let Some(earlier) = self.ctx.st.earlier_facts(s) else {
            return Ok(None);
        };
        if !earlier.has(&key) || !self.is_stored(c) {
            return Ok(None);
        }
        let rows = self.rows(self.col_table(c)?)?;
        Ok(earlier.get(&key, rows, agg))
    }

    fn stored_key(&self, c: ColId) -> Option<(String, String)> {
        let info = self.cols.get(c)?;
        Some((self.tabs.get(info.table)?.lower.clone(), info.name.to_lowercase()))
    }

    /// Whether the rows of `c` are those of the opened file.
    fn is_stored(&mut self, c: ColId) -> bool {
        let Some((table, column)) = self.stored_key(c) else {
            return false;
        };
        let store = self.ctx.stored(&table).ok().flatten();
        store.is_some_and(|s| s.column_file_bytes(&table, &column).is_some())
    }

    /// Whether something is known of every column of `named`: a question that asks for
    /// them alone needs none of their rows.
    pub(super) fn all_known(&mut self, named: &[ColId]) -> bool {
        let s = self.ctx.s;
        let earlier = self.ctx.st.earlier_facts(s);
        let known = |c: &ColId| {
            self.stored_key(*c).is_some_and(|k| {
                earlier.as_ref().is_some_and(|e| e.has(&k)) || self.ctx.st.outlasting_facts(&k).is_some()
            })
        };
        !named.is_empty() && named.iter().all(known)
    }

    /// Notes that `agg(c)` in `fc` is `v`: a fact once the evaluation ends well, where it is over every row.
    pub(super) fn whole_found(&mut self, agg: Agg, c: ColId, fc: &FCtx, v: &V) -> Result<(), Fail> {
        if agg != Agg::CountRows
            && facts::is_fact(v)
            && self.over_all(c, fc)?
            && let Some(facts) = self.facts_of(c)
        {
            self.ctx.st.facts_due.push((facts, agg, v.clone()));
        }
        Ok(())
    }
}

impl Engine<'_, '_> {
    /// The code of `b` for each code of `a`, two columns of one table, when `a` tells `b`: every row with one value of
    /// `a` has the same value of `b`. Looked for once for the data of the two; `None`: it does not, or it is not known.
    pub(super) fn codes_told(&mut self, a: ColId, b: ColId) -> Result<Option<Arc<Vec<u32>>>, Fail> {
        if !facts::on() {
            return Ok(None);
        }
        let (da, db) = (self.col(a)?, self.col(b)?);
        let tells = Arc::clone(&da.derived.get().tells);
        if let Some(told) = tells.get(&db) {
            return Ok(told);
        }
        // (segments read on demand may fail to be: what is seen of them is not held)
        let lazy = |d: &ColData| d.codes.as_packed().is_some_and(bicraft_scan::Packed::is_lazy);
        let (rows, codes) = (da.rows(), da.values.len());
        if lazy(&da) || lazy(&db) || db.rows() != rows {
            return Ok(None);
        }
        if !self.keep_soft(
            &|| "what a column tells of another".into(),
            codes.saturating_mul(4),
        ) {
            return Ok(None);
        }
        self.tick(1)?;
        let told = bicraft_scan::told(da.codes.col(), codes, db.codes.col()).map(Arc::new);
        // (two columns that have nothing to do with each other are told apart by the first rows)
        if told.is_some() {
            self.tick_scan(rows)?;
        }
        tells.hold(&db, told.clone());
        Ok(told)
    }
}

/// What is found of a column of numbers from the rows of each of its values, as [`Engine::finish`] finds it; `goes_on`
/// is asked before each fact, `None`: it said no.
pub(in crate::preview) fn facts_of_counts(
    d: &ColData,
    counts: &[u64],
    goes_on: &mut dyn FnMut() -> bool,
) -> Option<Vec<(Agg, V)>> {
    let currency = d.kinds().0;
    let nums = d.values.each(as_num);
    let mut found = Vec::new();
    for agg in [Agg::Sum, Agg::Avg, Agg::Median] {
        if !goes_on() {
            return None;
        }
        // (an error is told to who asks)
        let of = (!currency).then_some(nums.as_slice());
        if let Ok(v) = spread(agg, d, of, held_codes(counts)) {
            found.push((agg, v));
        }
    }
    let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
    let blank = counts.first().copied().unwrap_or(0);
    let valued = counts.iter().skip(1).fold(0u64, |a, n| a.saturating_add(*n));
    found.push((Agg::Count, blank_or(valued)));
    found.push((Agg::CountBlank, blank_or(blank)));
    Some(found)
}
