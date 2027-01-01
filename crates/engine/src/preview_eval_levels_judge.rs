//! What the judge of the tests keeps of the levels of a hierarchy
//! (`preview_eval_judge.rs`).
//!
//! Role: evaluate dax-expression row (in tests)

use super::super::Levels;
use super::super::Tab;
use super::super::V;
use super::super::tables::stored_row_key;
use super::*;
use std::collections::HashSet;
use std::sync::Arc;

/// The level ids of `t`'s rows, the columns read and whether every row is read: its
/// [`Levels`], else one id per row (rows of a table without subtotals are never merged).
pub(in crate::preview::general) fn ids_of(t: &Tab) -> (Vec<u64>, Vec<bool>, bool, bool) {
    match t {
        Tab::Tuples {
            cols,
            levels: Some(lv),
            ..
        } => {
            let mut read = lv.read.clone();
            read.resize(cols.len(), false);
            (lv.at.clone(), read, lv.whole, true)
        }
        other => ((0..other.len() as u64).collect(), Vec::new(), false, false),
    }
}

/// [`Levels`] for rows identified by tuples of ids (a row of a cross join: one id per table):
/// equal tuples get the same id.
pub(in crate::preview::general) fn composed(keys: &[Vec<u64>], read: Vec<bool>, whole: bool) -> Arc<Levels> {
    let mut index: std::collections::HashMap<&[u64], u64> = std::collections::HashMap::new();
    let mut at = Vec::with_capacity(keys.len());
    for k in keys {
        let next = index.len() as u64;
        at.push(*index.entry(k.as_slice()).or_insert(next));
    }
    Arc::new(Levels { at, read, whole })
}

/// `t` without its [`Levels`].
pub(in crate::preview::general) fn without_levels(t: Tab) -> Tab {
    match t {
        Tab::Tuples { cols, rows, .. } => Tab::Tuples {
            cols,
            rows,
            levels: None,
        },
        other => other,
    }
}

impl Engine<'_, '_> {
    /// The rows of `t` a reader of the columns `extra` (positions) sees: for a table with
    /// [`Levels`], one row per value of the columns read and level; else `t`.
    pub(in crate::preview::general) fn level_view(&mut self, t: Tab, extra: &[bool]) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            rows,
            levels: Some(lv),
        } = &t
        else {
            return Ok(t);
        };
        if lv.whole {
            return Ok(without_levels(t));
        }
        self.tick(rows.len())?;
        let keys = self.text_keys();
        let mut seen = HashSet::new();
        let mut kept = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let key: Vec<V> = row
                .iter()
                .enumerate()
                .filter(|(c, _)| {
                    lv.read.get(*c).copied().unwrap_or(true) || extra.get(*c).copied().unwrap_or(false)
                })
                .map(|(_, v)| v.clone())
                .collect();
            if seen.insert((lv.at.get(i).copied(), stored_row_key(&key, &keys))) {
                kept.push(row.clone());
            }
        }
        Ok(Tab::Tuples {
            cols: Arc::clone(cols),
            rows: kept.into(),
            levels: None,
        })
    }

    /// [`Engine::level_view`] for a reader evaluating `exprs` on each row: every row when they
    /// read more than the table's columns; an error when they turn a row into a filter.
    pub(in crate::preview::general) fn level_view_of(
        &mut self,
        t: Tab,
        exprs: &[&Expr],
    ) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            levels: Some(_),
            ..
        } = &t
        else {
            return Ok(t);
        };
        let cols = Arc::clone(cols);
        self.no_transition(exprs, &cols)?;
        let mut read = vec![false; cols.len()];
        if exprs.iter().all(|e| self.level_reads(e, &cols, &mut read, 0)) {
            self.level_view(t, &read)
        } else {
            Ok(without_levels(t))
        }
    }

    /// `t` after an operation that keeps its rows in order (`picked`: the positions kept) and
    /// may add columns (`added`), whose expressions `exprs` read: keeps the [`Levels`] of `src`
    /// with the columns they read, or none when they read more.
    pub(in crate::preview::general) fn keep_levels(
        &mut self,
        src: &Tab,
        out: Tab,
        picked: Option<&[usize]>,
        exprs: &[&Expr],
    ) -> Result<Tab, Fail> {
        let Tab::Tuples {
            cols,
            levels: Some(lv),
            ..
        } = src
        else {
            return Ok(out);
        };
        let cols = Arc::clone(cols);
        self.no_transition(exprs, &cols)?;
        let mut read = lv.read.clone();
        let whole = lv.whole || !exprs.iter().all(|e| self.level_reads(e, &cols, &mut read, 0));
        let at: Vec<u64> = match picked {
            Some(p) => p.iter().filter_map(|i| lv.at.get(*i).copied()).collect(),
            None => lv.at.clone(),
        };
        Ok(match out {
            Tab::Tuples { cols: oc, rows, .. } if rows.len() == at.len() => {
                // added columns are computed from the columns read: not read themselves
                read.resize(oc.len(), false);
                Tab::Tuples {
                    cols: oc,
                    rows,
                    levels: Some(Arc::new(Levels { at, read, whole })),
                }
            }
            other => other,
        })
    }
}
