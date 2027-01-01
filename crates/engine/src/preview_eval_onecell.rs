//! A query of one value reads its rows through its filters (`docs/dev/engine.md`, "Requests for an aggregation").
//! Role: filter column row (fast-path)
//!
//! `CALCULATE([Sales], Sales[Quantity] >= 8)` in each cell of a visual is one scan that sums for
//! every quantity, whose sums each cell adds up: the filter is a grouping column
//! ([`Engine::split_filters`]). Asked alone, as a card does, the same sum takes half the time or less
//! when the filter drops the rows as they are read. A query knows whether it has one value
//! ([`Engine::one_cell`]), and a condition on the scanned table's own column is then left to the scan: a
//! measure writes it, so it is the same in the next query. When it is not, the second one has the sums by the
//! column made and kept. A filter on another table's column, a slicer's most often, is a grouping from the
//! first: the next value picked is then read from the sums kept. Not where the rows lead to that table by many keys:
//! the grouping looks each row's member up in a table past the processor's cache, where the filter is a bit for each.

use std::collections::HashMap;

use bicraft_dax::ast::Expr;

use super::once::inside;
use super::storage::{AggKey, Store};
use super::{ColId, Engine, FKind, Fail, Filter, MAX_EXPR_DEPTH, TabId};
use crate::preview::limit;

/// Fewest rows of the table for the filter to be left to the scan: over fewer, every sum is made in
/// less time than the rest of a query takes.
const FEWEST_ROWS: usize = limit(1 << 17, 64);

/// Keys of another table from which its filter is left to the scan too ([`Engine::filters_alone`]).
const MANY_KEYS: usize = limit(1 << 17, 1 << 10);

/// Bytes of bitmaps a worker marks without waiting for memory.
const CACHED_BYTES: usize = limit(4 << 20, 64);

/// Expressions read to tell whether a query has one value: a longer one is not worth the time (measures
/// that each read two others hold twice as many at each level).
const MOST_READ: usize = 512;

/// What a query of one value may be made of beside operators, columns and measures: functions that
/// evaluate no expression for each of several rows or cells.
const PLAIN: &[&str] = &[
    "ROW",
    "SUMMARIZECOLUMNS",
    "CALCULATE",
    "KEEPFILTERS",
    "REMOVEFILTERS",
    "FILTER",
    "TREATAS",
    "ALL",
    "ALLEXCEPT",
    "ALLNOBLANKROW",
    "VALUES",
    "DISTINCT",
    "DATE",
    "YEAR",
    "MONTH",
    "DAY",
    "AND",
    "OR",
    "NOT",
    "DIVIDE",
    "COALESCE",
    "BLANK",
    "ROUND",
    "DATESBETWEEN",
    "DATESINPERIOD",
];

/// Aggregations of a column over the rows of a filter context.
const AGGREGATIONS: &[&str] = &[
    "SUM",
    "AVERAGE",
    "MIN",
    "MAX",
    "COUNT",
    "COUNTA",
    "COUNTROWS",
    "DISTINCTCOUNT",
    "DISTINCTCOUNTNOBLANK",
];

/// The filters a column had in the queries of one value: one, by its fingerprint, or (`None`) several.
pub(super) type Alone = HashMap<ColId, Option<u64>>;

/// What an expression evaluates.
#[derive(Default)]
struct Seen {
    /// Expressions read, those of the measures each time one is named.
    read: usize,
    aggregations: usize,
    /// Changes of the filter context.
    contexts: usize,
}

impl Engine<'_, '_> {
    /// Whether `exprs` give one value each, all from one filter context: none evaluates an expression
    /// for each of several rows, and one that changes the filters has one aggregation.
    pub(super) fn one_cell<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) -> bool {
        let mut seen = Seen::default();
        exprs.into_iter().all(|e| self.plain(e, &mut seen, 0))
            && (seen.contexts == 0 || (seen.contexts == 1 && seen.aggregations <= 1))
    }

    fn plain(&mut self, e: &Expr, seen: &mut Seen, depth: usize) -> bool {
        seen.read = seen.read.saturating_add(1);
        if depth > MAX_EXPR_DEPTH || seen.read > MOST_READ {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) => def.expr.as_ref().is_some_and(|body| self.plain(body, seen, d)),
                None => true,
            },
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if AGGREGATIONS.contains(&up.as_str()) {
                    seen.aggregations = seen.aggregations.saturating_add(1);
                    return args.iter().flatten().all(|a| self.plain(a, seen, d));
                }
                if up == "CALCULATE" {
                    seen.contexts = seen.contexts.saturating_add(1);
                }
                if up == "SUMMARIZECOLUMNS" && args.iter().flatten().any(|a| self.col_ref(a).is_some()) {
                    // (grouped)
                    return false;
                }
                let before = seen.aggregations;
                let plain =
                    PLAIN.contains(&up.as_str()) && args.iter().flatten().all(|a| self.plain(a, seen, d));
                // (a condition is evaluated for each value of its table)
                plain && (up != "FILTER" || seen.aggregations == before)
            }
            _ => inside(e).into_iter().all(|x| self.plain(x, seen, d)),
        }
    }

    /// In a query of one value over the `rows` rows of `t`, moves the filters of `keys` on a column of `t`, or of a table
    /// of [`MANY_KEYS`], that had no other to `base`.
    pub(super) fn filters_alone(
        &mut self,
        t: TabId,
        rows: usize,
        keys: &mut Vec<AggKey>,
        base: &mut Vec<Filter>,
    ) -> Result<(), Fail> {
        if !self.alone || rows < FEWEST_ROWS {
            return Ok(());
        }
        for key in std::mem::take(keys) {
            let (column, _, lut, filters) = &key;
            if self.col_table(*column)? != t && lut.keys() < MANY_KEYS {
                keys.push(key);
                continue;
            }
            match self.filter_as_before(*column, filters)? {
                true => base.extend(key.3),
                false => keys.push(key),
            }
        }
        Ok(())
    }

    /// Whether `filters` keep values of `column` they kept each time they were asked about.
    fn filter_as_before(&mut self, column: ColId, filters: &[Filter]) -> Result<bool, Fail> {
        let mut now = 0u64;
        for f in filters {
            now = now.rotate_left(7) ^ self.filter_fp(f)?;
        }
        let codes = filters
            .iter()
            .all(|f| matches!(f.kind, FKind::Code(_) | FKind::Codes(_) | FKind::Limits(_)));
        let store: &mut Store = self.store_mut()?;
        let known = store.alone.entry(column).or_insert(Some(now));
        if *known != Some(now) {
            *known = None;
        }
        Ok(codes && known.is_some())
    }

    /// For the distinct values of a column of `card` codes by the columns of `keys` in each of `cells`
    /// groups of others: moves to `base` the filters on a column of `t` that are the same in every cell
    /// so far (the condition of a measure), while the bitmaps of the groups are more than a worker's
    /// cache holds. Each value of such a column multiplies them, for one the cells read.
    pub(super) fn conditions_apart(
        &mut self,
        t: TabId,
        (rows, card, cells): (usize, usize, usize),
        keys: &mut Vec<AggKey>,
        base: &mut Vec<Filter>,
    ) -> Result<(), Fail> {
        if rows < FEWEST_ROWS {
            return Ok(());
        }
        let mut own: Vec<(usize, ColId)> = Vec::new();
        for (c, _, l, _) in keys.iter() {
            if self.col_table(*c)? == t {
                own.push((l.card, *c));
            }
        }
        own.sort_unstable();
        while let Some((_, column)) = own.pop() {
            let groups = keys
                .iter()
                .fold(cells, |n, (_, _, l, _)| n.saturating_mul(l.card.max(1)));
            if groups.saturating_mul(card.div_ceil(8)) <= CACHED_BYTES {
                break;
            }
            let Some(i) = keys.iter().position(|(c, ..)| *c == column) else {
                break;
            };
            let filters = keys.get(i).map(|k| k.3.clone()).unwrap_or_default();
            if self.filter_as_before(column, &filters)? {
                base.extend(keys.remove(i).3);
                #[cfg(test)]
                APART.with(|c| c.set(c.get().saturating_add(1)));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
thread_local! {
    /// Conditions [`Engine::conditions_apart`] left to the scan in this thread.
    static APART: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::preview::general) fn conditions_left() -> usize {
    APART.with(std::cell::Cell::get)
}

#[cfg(test)]
#[path = "preview_eval_onecell_tests.rs"]
mod tests;
